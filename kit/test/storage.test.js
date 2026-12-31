// The storage layer (decision 55) against a scripted host with a disk of its
// own: values read synchronously at load, saves behind with the revision the
// client holds, a conflict the page's value wins, `storage` events for
// changes on disk, the names of awkward keys, the store's bound, and what
// a store that cannot save does. The client and the layer run in a context
// of their own whose global object is the guest's window, as injected.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import vm from "node:vm";
import { build } from "../build.mjs";

const client = readFileSync(new URL("../dist/artidir-client.js", import.meta.url), "utf8");
const layer = readFileSync(new URL("../dist/artidir-storage.js", import.meta.url), "utf8");
const APP = "main:apps/tool";
const revision = (text) => "sha256:" + createHash("sha256").update(text).digest("hex");

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function until(done, ms = 5000) {
  for (const end = Date.now() + ms; !done(); await wait(2)) {
    if (Date.now() > end) throw new Error(`not done within ${ms} ms`);
  }
}

/**
 * A guest with the client and the layer injected over `disk` (file → text),
 * and a host that keeps that disk as the core would: a save under a stale
 * base is a conflict, a create over a file is `exists`, a `.json` file must
 * be JSON. `config` overrides what the core composed; `hold` delays the
 * host's answers to saves until released.
 */
function guest({ disk = {}, config = {}, writable = true, capabilities = { experimental: { "artidir/dirty": {} } }, page = "" } = {}) {
  const files = new Map(Object.entries(disk));
  const modified = new Map([...files.keys()].map((file, i) => [file, 1000 + i]));
  const calls = [];
  const sent = [];
  const listeners = {};
  const errors = [];
  const refuse = {};
  let holding = null;
  let inFlight = 0;
  let mostInFlight = 0;
  const state = () => ({
    app: APP,
    writable,
    files: [...files.keys()].sort().map((file) => ({ file, revision: revision(files.get(file)), state: "valid", writable })),
    truncated: false,
  });
  const error = (reason, more = {}) => ({ isError: true, error: { reason, ...more } });
  const tools = {
    arti_save({ file, text, baseRevision }) {
      if (refuse[file]) return error(refuse[file]);
      const current = files.get(file);
      if (baseRevision === null && current !== undefined) return error("exists", { ref: `${APP}/${file}` });
      if (baseRevision !== null && current === undefined) return error("not_found");
      if (baseRevision !== null && revision(current) !== baseRevision) return error("conflict", { current: { revision: revision(current), content: current } });
      // The core's JSON refuses a lone surrogate's escape, as serde does.
      if (file.endsWith(".json")) {
        try {
          JSON.parse(text);
        } catch {
          return error("invalid_json", { offset: 0 });
        }
        if (/\\ud8/i.test(text)) return error("invalid_json", { offset: 0 });
      }
      files.set(file, text);
      modified.set(file, Date.now());
      return { file, revision: revision(text) };
    },
    arti_delete({ file, baseRevision }) {
      const current = files.get(file);
      if (current === undefined) return error("not_found");
      if (baseRevision === null) return error("invalid_params", { pointer: "/arguments/baseRevision" });
      if (revision(current) !== baseRevision) return error("conflict", { current: { revision: revision(current) } });
      files.delete(file);
      return { file };
    },
    arti_read({ file }) {
      const text = files.get(file);
      if (text === undefined) return error("not_found");
      return read(file, text);
    },
    arti_read_many({ glob }) {
      const prefix = glob.replace(/\*$/, "");
      const out = [...files.keys()].filter((f) => f.startsWith(prefix) && !f.slice(prefix.length).includes("/")).sort();
      return { files: out.map((file) => read(file, files.get(file))), truncated: false };
    },
  };
  function read(file, text) {
    if (file.endsWith(".json")) {
      try {
        return { file, content: JSON.parse(text), encoding: "json", revision: revision(text), state: "valid" };
      } catch {}
    }
    return { file, content: text, encoding: "utf8", revision: revision(text), state: "valid" };
  }
  const deliver = (data) => (listeners.message || []).forEach((fn) => fn({ source: parent, data }));
  function answer(message) {
    const reply = (result) => deliver({ jsonrpc: "2.0", id: message.id, result });
    if (message.method === "ui/initialize") {
      reply({ protocolVersion: "2026-01-26", hostInfo: { name: "test", version: "1" }, hostCapabilities: capabilities, hostContext: {} });
    } else if (message.method === "ui/notifications/initialized") {
      deliver({ jsonrpc: "2.0", method: "ui/notifications/tool-result", params: { structuredContent: state() } });
    } else if (message.method === "tools/call") {
      const { name, arguments: args } = message.params;
      calls.push({ name, ...args });
      assert.equal(args.app, APP);
      const run = () => {
        inFlight--;
        const out = tools[name](args);
        if (out && out.isError) reply({ content: [], structuredContent: out.error, isError: true });
        else reply({ content: [], structuredContent: out });
      };
      inFlight++;
      mostInFlight = Math.max(mostInFlight, inFlight);
      if (holding && name === "arti_save") holding.push(run);
      else setTimeout(run, 1);
    }
  }
  const parent = {
    postMessage(message) {
      const copy = JSON.parse(JSON.stringify(message));
      sent.push(copy);
      queueMicrotask(() => answer(copy));
    },
  };
  class Storage {
    getItem() {
      throw new TypeError("Illegal invocation");
    }
    get [Symbol.toStringTag]() {
      return "Storage";
    }
  }
  class StorageEvent extends Event {
    constructor(type, init = {}) {
      // WebKit's refuses a storageArea that is not its own Storage.
      if (init.storageArea !== undefined && init.storageArea !== null) throw new TypeError("not a Storage");
      super(type);
      for (const name of ["key", "oldValue", "newValue", "url"]) Object.defineProperty(this, name, { value: init[name] ?? null });
      Object.defineProperty(this, "storageArea", { value: null, configurable: true });
    }
  }
  const window = {
    parent,
    location: { href: "about:srcdoc" },
    addEventListener: (type, fn) => (listeners[type] ||= []).push(fn),
    dispatchEvent: (event) => (listeners[event.type] || []).forEach((fn) => fn(event)),
    document: { documentElement: { dataset: {}, style: { setProperty() {} } } },
    console: { error: (...a) => errors.push(a.join(" ")) },
    Storage,
    StorageEvent,
    Event,
    DOMException,
    setTimeout,
    clearTimeout,
    TextEncoder,
  };
  window.window = window;
  window.self = window;
  const context = vm.createContext(window);
  const files0 = [...files.keys()].filter((f) => f.startsWith("data/storage/")).sort()
    .map((file) => ({ file, text: files.get(file), revision: revision(files.get(file)), modified: modified.get(file) }));
  const composed = { files: files0, read: true, page: false, truncated: false, limits: { StorageMaxBytes: 5242880, StorageMaxKeys: 1000, SegmentMaxBytes: 255 }, ...config };
  vm.runInContext(`(${client.trim()})(${JSON.stringify({ host: "desktop", bridge: 2, limits: {} })});`, context);
  vm.runInContext(`(${layer.trim()})(${JSON.stringify(composed)});`, context);
  // The page's own script, which runs after the injections.
  const pageOut = page ? vm.runInContext(page, context) : undefined;
  const events = [];
  window.addEventListener("storage", (e) => events.push({ key: e.key, oldValue: e.oldValue, newValue: e.newValue, area: e.storageArea === window.localStorage }));
  return {
    window,
    run: (code) => vm.runInContext(code, context),
    files,
    calls,
    sent,
    events,
    errors,
    refuse,
    pageOut,
    deliver,
    changed: (file) => deliver({ jsonrpc: "2.0", method: "notifications/artidir/changed", params: { file, revision: files.has(file) ? revision(files.get(file)) : null } }),
    dirt: () => sent.filter((m) => m.method === "notifications/artidir/dirty").map((m) => m.params.dirty),
    logs: () => sent.filter((m) => m.method === "notifications/artidir/log").map((m) => m.params.message),
    hold: () => { holding = []; },
    release: () => { const runs = holding || []; holding = null; runs.forEach((r) => setTimeout(r, 1)); },
    mostInFlight: () => mostInFlight,
    inFlight: () => inFlight,
    initialized: () => sent.some((m) => m.method === "ui/notifications/initialized"),
  };
}

const saves = (g) => g.calls.filter((c) => c.name === "arti_save" || c.name === "arti_delete");
/** Resolves once the guest is quiet: nothing in flight, nothing dirty, for 30 ms. */
async function settled(g) {
  const quiet = () => g.initialized() && g.inFlight() === 0 && g.dirt().at(-1) !== true;
  for (let since = null; ; await wait(2)) {
    if (!quiet()) since = null;
    else if (since === null) since = Date.now();
    else if (Date.now() - since >= 30) return;
  }
}

test("values are there from the page's first line, as the exact text on disk", () => {
  const json = '{"a": 1.0, "big": 12345678901234567890, "b": [ ]}';
  const g = guest({
    disk: { "data/storage/todos.json": json, "data/storage/name.txt": "Ayşe", "data/storage/~54heme.txt": "dark", "data/board.json": "{}" },
    page: "JSON.stringify([localStorage.getItem('todos'), localStorage.name, window.localStorage.getItem('Theme'), localStorage.length, localStorage.getItem('none')])",
  });
  assert.deepEqual(JSON.parse(g.pageOut), [json, "Ayşe", "dark", 3, null]);
  assert.equal(g.run("localStorage instanceof Storage"), true);
  assert.equal(g.run("Object.prototype.toString.call(localStorage)"), "[object Storage]");
  assert.deepEqual(JSON.parse(g.run("JSON.stringify(Object.keys(localStorage).sort())")), ["Theme", "name", "todos"]);
  assert.equal(g.run("'todos' in localStorage && !('nope' in localStorage)"), true);
  assert.equal(g.run("JSON.parse(JSON.stringify(localStorage)).name"), "Ayşe");
});

test("a key is a file in data/storage/, its name kept or encoded so no two keys meet", async () => {
  const g = guest();
  const keys = {
    theme: "theme.txt",
    "todo-list_v2.backup": "todo-list_v2.backup.txt",
    Theme: "~54heme.txt",
    "": "~.txt",
    ".hidden": "~2ehidden.txt",
    "a/b": "a~2fb.txt",
    "a~b": "a~7eb.txt",
    "مهام": "~d9~85~d9~87~d8~a7~d9~85.txt",
    "🙂": "~f0~9f~99~82.txt",
    "x.json": "x.json.txt",
  };
  for (const key of Object.keys(keys)) g.window.localStorage.setItem(key, "v");
  await settled(g);
  const made = [...g.files.keys()].sort();
  assert.deepEqual(made, Object.values(keys).map((name) => `data/storage/${name}`).sort());
  for (const name of Object.values(keys)) assert.match(name, /^[a-z0-9._~-]+$/, "lowercase ASCII only: no fold meets two names");
  // Read back, each name gives its key again.
  const again = guest({ disk: Object.fromEntries(made.map((f) => [f, "v"])) });
  assert.deepEqual(JSON.parse(again.run("JSON.stringify(Object.keys(localStorage).sort())")), Object.keys(keys).sort());
});

test("only a canonical name is a key's", () => {
  const g = guest({
    disk: {
      "data/storage/Theme.json": "1",
      "data/storage/~4E.txt": "x",
      "data/storage/~61.txt": "x",
      "data/storage/.x.txt": "x",
      "data/storage/notes.md": "x",
      "data/storage/sub/a.txt": "x",
      "data/storage/ok.txt": "yes",
    },
  });
  assert.deepEqual(JSON.parse(g.run("JSON.stringify(Object.keys(localStorage))")), ["ok"]);
});

test("a key too long for a file name, or not well-formed, throws as a full store does", () => {
  const g = guest();
  const thrown = g.run(`(() => { try { localStorage.setItem("${"K".repeat(100)}", "v"); return "kept"; } catch (e) { return e.name + ":" + (e instanceof DOMException); } })()`);
  assert.equal(thrown, "QuotaExceededError:true");
  assert.equal(g.run(`(() => { try { localStorage.setItem("\\ud800", "v"); return "kept"; } catch (e) { return e.name; } })()`), "QuotaExceededError");
  assert.equal(g.run("localStorage.length"), 0, "nothing changed");
  assert.equal(g.run(`localStorage.setItem("${"k".repeat(240)}", "v"); localStorage.length`), 1, "a long key that fits is kept");
});

test("a write saves behind: once per key, the latest value, with the revision held, the page dirty until it is saved", async () => {
  const g = guest({ disk: { "data/storage/count.json": "1" } });
  g.run("localStorage.setItem('count', '2'); localStorage.setItem('count', '3'); localStorage.count = 4; localStorage.setItem('note', 'hi')");
  assert.equal(g.run("localStorage.getItem('count')"), "4", "the store changes at once");
  await settled(g);
  const done = saves(g);
  assert.deepEqual(done.map((c) => [c.name, c.file, c.text, c.baseRevision]), [
    ["arti_save", "data/storage/count.json", "4", revision("1")],
    ["arti_save", "data/storage/note.txt", "hi", null],
  ]);
  assert.deepEqual(g.dirt(), [true, false]);
  assert.equal(g.files.get("data/storage/count.json"), "4");
  // A write that changes nothing saves nothing.
  g.run("localStorage.setItem('count', '4')");
  await wait(20);
  assert.equal(saves(g).length, 2);
  // A removal deletes the file under its revision.
  g.run("delete localStorage.note");
  await settled(g);
  assert.deepEqual(saves(g).at(-1), { name: "arti_delete", app: APP, file: "data/storage/note.txt", baseRevision: revision("hi") });
  assert.equal(g.files.has("data/storage/note.txt"), false);
});

test("a value that changes form saves its new file first, then removes the old", async () => {
  const g = guest({ disk: { "data/storage/v.json": "[1]" } });
  g.run("localStorage.setItem('v', 'not json')");
  await settled(g);
  assert.deepEqual(saves(g).map((c) => [c.name, c.file]), [["arti_save", "data/storage/v.txt"], ["arti_delete", "data/storage/v.json"]]);
  assert.deepEqual([...g.files.keys()], ["data/storage/v.txt"]);
  // Both files there: the one modified later wins, and the other goes at
  // the key's next write.
  const both = guest({ disk: { "data/storage/w.json": "1", "data/storage/w.txt": "newer" } });
  assert.equal(both.run("localStorage.getItem('w')"), "newer");
  both.run("localStorage.setItem('w', '2')");
  await settled(both);
  assert.deepEqual([...both.files.keys()], ["data/storage/w.json"]);
  assert.equal(both.files.get("data/storage/w.json"), "2");
});

test("a value the core does not take as JSON is kept as text", async () => {
  const g = guest();
  g.run(`localStorage.setItem('s', '"\\\\ud800"')`);
  await settled(g);
  assert.deepEqual([...g.files.keys()], ["data/storage/s.txt"]);
  assert.equal(g.files.get("data/storage/s.txt"), '"\\ud800"');
});

test("on a conflict the page's value wins for that key", async () => {
  const g = guest({ disk: { "data/storage/k.txt": "old" } });
  await until(g.initialized);
  // Another writer changes the file before the page's save reaches it.
  g.files.set("data/storage/k.txt", "theirs");
  g.run("localStorage.setItem('k', 'mine')");
  await settled(g);
  assert.equal(g.files.get("data/storage/k.txt"), "mine");
  const tried = saves(g).map((c) => c.baseRevision);
  assert.deepEqual(tried, [revision("old"), revision("theirs")], "read again, then saved over it");
  assert.equal(g.run("localStorage.k"), "mine");
});

test("a change on disk updates the store and dispatches storage; a key being saved keeps the page's value", async () => {
  const g = guest({ disk: { "data/storage/a.txt": "1", "data/storage/b.json": "[]" } });
  await until(g.initialized);
  g.files.set("data/storage/a.txt", "2");
  g.changed("data/storage/a.txt");
  await until(() => g.events.length === 1);
  assert.deepEqual(g.events[0], { key: "a", oldValue: "1", newValue: "2", area: true });
  assert.equal(g.run("localStorage.a"), "2");
  // A new key, then a key removed.
  g.files.set("data/storage/~43.json", '{"x": 1}');
  g.changed("data/storage/~43.json");
  g.files.delete("data/storage/b.json");
  g.changed("data/storage/b.json");
  await until(() => g.events.length === 3);
  assert.deepEqual(g.events.slice(1), [
    { key: "C", oldValue: null, newValue: '{"x":1}', area: true },
    { key: "b", oldValue: "[]", newValue: null, area: true },
  ]);
  // The page's pending value wins over the disk's.
  g.hold();
  g.run("localStorage.setItem('a', 'page')");
  g.files.set("data/storage/a.txt", "disk");
  g.changed("data/storage/a.txt");
  await wait(20);
  g.release();
  await settled(g);
  assert.equal(g.run("localStorage.a"), "page");
  assert.equal(g.files.get("data/storage/a.txt"), "page");
  assert.equal(g.events.length, 3);
  // A change of the folder reads it again.
  g.files.set("data/storage/a.txt", "folder");
  g.files.set("data/storage/d.txt", "new");
  g.deliver({ jsonrpc: "2.0", method: "notifications/artidir/changed", params: { dir: "data/storage" } });
  await until(() => g.events.length === 5);
  assert.deepEqual(g.events.slice(3).map((e) => [e.key, e.newValue]).sort(), [["a", "folder"], ["d", "new"]]);
});

test("the store opens the session at load and takes what changed since it was composed", async () => {
  const g = guest({ disk: { "data/storage/a.txt": "composed", "data/storage/gone.txt": "x" }, config: {} });
  // The core composed these values; the disk moved on before InitialState.
  g.files.set("data/storage/a.txt", "newer");
  g.files.delete("data/storage/gone.txt");
  await until(() => g.events.length === 2);
  assert.deepEqual(g.events.map((e) => [e.key, e.newValue]).sort(), [["a", "newer"], ["gone", null]]);
});

test("the store holds at most its bound, and a write past it throws QuotaExceededError and changes nothing", async () => {
  const g = guest({ config: { limits: { StorageMaxBytes: 20, StorageMaxKeys: 3, SegmentMaxBytes: 255 } } });
  g.run("localStorage.setItem('ab', '0123456789')"); // 12 bytes
  const over = g.run("(() => { try { localStorage.setItem('cd', '0123456789'); return 'kept'; } catch (e) { return e.name + ':' + e.code; } })()");
  assert.equal(over, "QuotaExceededError:22");
  assert.equal(g.run("localStorage.getItem('cd')"), null);
  assert.equal(g.run("localStorage.setItem('ab', 'é'); localStorage.ab"), "é", "a smaller value fits");
  g.run("localStorage.x = '1'; localStorage.y = '1'");
  assert.equal(g.run("(() => { try { localStorage.z = '1'; return 'kept'; } catch (e) { return e.name; } })()"), "QuotaExceededError", "at most StorageMaxKeys keys");
  await settled(g);
});

test("sessionStorage is a store in memory: it saves nothing and hears nothing", async () => {
  const g = guest();
  g.run("sessionStorage.setItem('s', '1'); sessionStorage.t = '2'");
  assert.equal(g.run("sessionStorage.getItem('s') + sessionStorage.t + sessionStorage.length"), "122");
  assert.equal(g.run("localStorage.length"), 0);
  await settled(g);
  assert.equal(saves(g).length, 0);
});

test("saves run a few keys at a time, leaving the page room in the host's budget", async () => {
  const g = guest();
  await until(g.initialized);
  g.run("for (let i = 0; i < 20; i++) localStorage.setItem('k' + i, String(i))");
  await settled(g);
  assert.equal(saves(g).length, 20);
  assert.ok(g.mostInFlight() <= 4, `${g.mostInFlight()} in flight`);
  g.run("localStorage.clear()");
  await settled(g);
  assert.equal([...g.files.keys()].length, 0);
  assert.ok(g.mostInFlight() <= 4);
});

test("teardown answers once the pending saves are saved", async () => {
  const g = guest();
  await until(g.initialized);
  g.hold();
  g.run("localStorage.setItem('last', 'word')");
  await wait(5);
  g.deliver({ jsonrpc: "2.0", id: "td", method: "ui/resource-teardown", params: {} });
  await wait(20);
  assert.equal(g.sent.some((m) => m.id === "td"), false, "not before the save");
  g.release();
  await until(() => g.sent.some((m) => m.id === "td"));
  assert.equal(g.files.get("data/storage/last.txt"), "word");
});

test("the page's own dirty flag and the store's are one flag that either holds", async () => {
  const g = guest();
  await until(g.initialized);
  g.run("artidir.setDirty(true)");
  g.run("localStorage.setItem('a', 'one')");
  await until(() => g.files.has("data/storage/a.txt"));
  await wait(10);
  assert.equal(g.dirt().at(-1), true, "the page still holds input");
  g.run("artidir.setDirty(false)");
  await until(() => g.dirt().length === 2);
  assert.deepEqual(g.dirt(), [true, false]);
});

test("a store that cannot save keeps the page's values for the session and says so once", async () => {
  // A lone page: the core read no data/storage/.
  const lone = guest({ config: { read: false, page: true, files: [] }, writable: false });
  lone.run("localStorage.setItem('a', '1'); localStorage.setItem('b', '2')");
  assert.equal(lone.run("localStorage.a + localStorage.b"), "12");
  await wait(30);
  assert.equal(lone.calls.length, 0, "no save, no read");
  assert.equal(lone.initialized(), false, "and no session of its own");
  assert.deepEqual(lone.dirt(), []);
  assert.equal(lone.logs().length, 1);
  assert.match(lone.logs()[0], /make it an app/);
  // An app whose manifest is ignored.
  const readOnly = guest({ disk: { "data/storage/a.txt": "1" }, writable: false });
  await until(readOnly.initialized);
  readOnly.run("localStorage.setItem('a', '2')");
  await wait(30);
  assert.equal(saves(readOnly).length, 0);
  assert.deepEqual(readOnly.dirt(), []);
  assert.equal(readOnly.run("localStorage.a"), "2");
  // A save refused for good.
  const refused = guest();
  await until(refused.initialized);
  refused.refuse["data/storage/a.txt"] = "forbidden";
  refused.run("localStorage.setItem('a', 'one')");
  await until(() => refused.dirt().at(-1) === false);
  refused.run("localStorage.setItem('b', 'two')");
  await wait(30);
  assert.equal(saves(refused).length, 1, "nothing more is tried");
  assert.equal(refused.logs().filter((m) => /not allowed/.test(m)).length, 1);
});

test("dist/artidir-storage.js is current and can sit inside a script element", async () => {
  const { storage } = await build();
  assert.equal(layer, storage, "run `npm run build` and commit dist/");
  assert.ok(storage.startsWith("(function(") && storage.trim().endsWith("})"));
  assert.ok(!storage.includes("</script"));
});
