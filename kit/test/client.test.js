// @artidir/client against a scripted host (spec/bridge.md): the handshake,
// reads and saves with tracked revisions, the artidir extension, the
// outbox, and the reporter in both hosts. The client runs in a context of
// its own with a fake window; the host answers through postMessage as a real
// one would.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import vm from "node:vm";
import { build } from "../build.mjs";

const script = readFileSync(new URL("../dist/artidir-client.js", import.meta.url), "utf8");
const LIMITS = { BridgeInFlightMax: 8, ReporterConnectMs: 30, DiagnosticMessageMaxBytes: 16, DiagnosticsRateMax: 3 };
const STATE = { app: "main:apps/tasks", writable: true, files: [{ file: "data/board.json", revision: "sha256:r0", state: "valid", writable: true }], truncated: false };

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
/** Resolves once `done()` holds, polling; fails after `ms`. */
async function until(done, ms = 5000) {
  for (const end = Date.now() + ms; !done(); await wait(2)) {
    if (Date.now() > end) throw new Error(`not done within ${ms} ms`);
  }
}

/** A guest window with the client injected, and a host that answers. */
function guest({ host = "desktop", capabilities = {}, tools = {}, answerInitialize = true, state = STATE } = {}) {
  const listeners = {};
  const sent = [];
  // Each message as the client posted it, before a clone through JSON,
  // which drops a member whose value is undefined, as postMessage does not.
  const posted = [];
  const variables = {};
  const root = { dataset: {}, style: { setProperty: (k, v) => { variables[k] = v; } } };
  const parent = {
    postMessage(message) {
      // Cloned out of the client's realm, as postMessage would.
      posted.push(message);
      // A clone takes what JSON does not, and the desktop host drops, with
      // no answer, a text that is not JSON or holds half a character.
      let text;
      try { text = JSON.stringify(message); } catch { return; }
      if (/\\ud[89a-f]/.test(text)) return;
      const copy = JSON.parse(text);
      sent.push(copy);
      queueMicrotask(() => answer(JSON.parse(JSON.stringify(copy))));
    },
  };
  const window = { parent, addEventListener: (type, fn) => (listeners[type] ||= []).push(fn), document: { documentElement: root } };
  const errors = [];
  const context = vm.createContext({
    window,
    document: window.document,
    console: { error: (...a) => errors.push(a.join(" ")) },
    setTimeout,
    Promise,
    Date,
    JSON,
    TextEncoder,
  });
  const deliver = (data, source = parent) => (listeners.message || []).forEach((fn) => fn({ source, data }));
  const fire = (type, event) => (listeners[type] || []).forEach((fn) => fn(event));
  function answer(message) {
    const reply = (result) => deliver({ jsonrpc: "2.0", id: message.id, result });
    if (message.method === "ui/initialize" && answerInitialize) {
      reply({
        protocolVersion: "2026-01-26",
        hostInfo: { name: "test", version: "1" },
        hostCapabilities: capabilities,
        hostContext: { theme: "dark", styles: { variables: { "--color-text-primary": "#eee" } } },
      });
    } else if (message.method === "ui/notifications/initialized") {
      deliver({ jsonrpc: "2.0", method: "ui/notifications/tool-input", params: { arguments: { app: state.app } } });
      deliver({ jsonrpc: "2.0", method: "ui/notifications/tool-result", params: { structuredContent: state } });
    } else if (message.method === "tools/call") {
      const handler = tools[message.params.name];
      if (!handler) return;
      const send = (out) => {
        if (out && out.isError) reply({ content: [], structuredContent: out.error, isError: true });
        else reply({ content: [], structuredContent: out });
      };
      // A handler may answer later, as a host that is busy does.
      const out = handler(message.params.arguments);
      if (out && typeof out.then === "function") out.then(send);
      else send(out);
    } else if (message.method === "ui/open-link") {
      reply({});
    }
  }
  vm.runInContext(`(${script.trim()})(${JSON.stringify({ host, bridge: 2, limits: LIMITS })});`, context);
  return { artidir: window.artidir, sent, posted, deliver, fire, variables, root, errors, window };
}

const methods = (sent) => sent.map((m) => m.method);

test("the session opens on first use and resolves to InitialState", async () => {
  const g = guest();
  assert.deepEqual(g.sent, [], "nothing before first use");
  const state = await g.artidir.connect();
  assert.deepEqual(state, STATE);
  assert.deepEqual(methods(g.sent), ["ui/initialize", "ui/notifications/initialized"]);
  assert.equal(g.sent[0].params.protocolVersion, "2026-01-26");
  assert.equal(g.artidir.theme, "dark");
  assert.equal(g.root.dataset.theme, "dark");
  assert.equal(g.variables["--color-text-primary"], "#eee");
  assert.equal(await g.artidir.connect(), state, "one session");
  assert.equal(methods(g.sent).filter((m) => m === "ui/initialize").length, 1);
  g.deliver({ jsonrpc: "2.0", method: "ui/notifications/host-context-changed", params: { theme: "light" } });
  assert.equal(g.artidir.theme, "light");
});

test("saves pass the revision read and run one after another", async () => {
  const bases = [];
  let n = 0;
  const g = guest({
    tools: {
      arti_read: () => ({ file: "data/board.json", content: { v: 1 }, encoding: "json", revision: "sha256:r1", state: "valid" }),
      arti_save: (args) => {
        bases.push(args.baseRevision);
        assert.equal(args.app, STATE.app, "every call names its app");
        return { file: args.file, revision: `sha256:s${++n}` };
      },
    },
  });
  const read = await g.artidir.read("data/board.json");
  assert.deepEqual(read.content, { v: 1 });
  const saves = [g.artidir.save("data/board.json", { v: 2 }), g.artidir.save("data/board.json", { v: 3 })];
  const results = await Promise.all(saves);
  assert.deepEqual(bases, ["sha256:r1", "sha256:s1"], "the second waits for the first's revision");
  assert.deepEqual(results.map((r) => r.revision), ["sha256:s1", "sha256:s2"]);
  const text = await g.artidir.saveText("data/new.md", "# New");
  assert.equal(bases[2], null, "a file never read is created");
  assert.equal(text.revision, "sha256:s3");
  const sent = g.sent.filter((m) => m.method === "tools/call").map((m) => m.params.arguments);
  assert.deepEqual(sent.at(-1), { file: "data/new.md", baseRevision: null, text: "# New", app: STATE.app });
});

test("a page that asks for many files at once never has more than the host's budget waiting, and gets them all", async () => {
  let waiting = 0, most = 0, refused = 0;
  const g = guest({
    tools: {
      arti_read: async ({ file }) => {
        // The host may still count what it just answered, and refuse.
        if (file === "data/9.md" && refused++ < 2) {
          g.deliver({ jsonrpc: "2.0", id: g.sent.at(-1).id, error: { code: -32020, message: "busy", data: { reason: "busy" } } });
          return new Promise(() => {});
        }
        most = Math.max(most, ++waiting);
        await wait(1);
        waiting--;
        return { file, content: file, encoding: "utf8", revision: "sha256:r" };
      },
      arti_save: ({ file }) => ({ file, revision: "sha256:s" }),
    },
  });
  const files = Array.from({ length: 40 }, (_, i) => `data/${i}.md`);
  const reads = files.map((file) => g.artidir.read(file));
  // What is no JSON rejects, and holds no place.
  const unsent = Promise.all(files.map((file) => assert.rejects(g.artidir.save(file, 1n), { reason: "internal" })));
  assert.deepEqual((await Promise.all(reads)).map((r) => r.content), files);
  await unsent;
  assert.equal(refused, 3, "refused twice, then read");
  assert.equal(most, LIMITS.BridgeInFlightMax);
  assert.equal((await g.artidir.save("data/x.json", 1)).revision, "sha256:s");
});

test("a save that waits keeps the value it was given, and half a character as a file can hold it", async () => {
  const saved = [];
  const g = guest({ tools: { arti_save: (args) => { saved.push(args.data); return { file: args.file, revision: "sha256:s" }; } } });
  await g.artidir.connect();
  // More than the host's budget, each with a title cut in the middle of 😀.
  const value = { title: "x😀".slice(0, 2), n: 0 };
  const saves = Array.from({ length: 12 }, (_, i) => g.artidir.save(`data/${i}.json`, value));
  await wait(0);
  value.n = 1;
  await Promise.all(saves);
  assert.deepEqual(saved, Array(12).fill({ title: "x\ufffd", n: 0 }));
});

test("a conflict rejects with the current revision and value and changes nothing known", async () => {
  const bases = [];
  const g = guest({
    tools: {
      arti_save: (args) => {
        bases.push(args.baseRevision);
        return bases.length === 1
          ? { isError: true, error: { reason: "conflict", current: { revision: "sha256:other", content: { v: 9 } } } }
          : { file: args.file, revision: "sha256:ok" };
      },
    },
  });
  // The content comes in the save's form: a JSON value for save().
  await assert.rejects(
    g.artidir.save("data/board.json", { v: 2 }),
    (e) => e.reason === "conflict" && e.current.revision === "sha256:other" && e.current.content.v === 9,
  );
  await g.artidir.save("data/board.json", { v: 2 });
  assert.deepEqual(bases, ["sha256:r0", "sha256:r0"], "InitialState's revision until a save succeeds");
});

test("a missing file is created, and a removed one is known absent", async () => {
  const saved = [];
  const g = guest({
    tools: {
      arti_read: () => ({ isError: true, error: { reason: "not_found" } }),
      arti_save: (args) => { saved.push(args.baseRevision); return { file: args.file, revision: "sha256:c" }; },
      arti_delete: (args) => { saved.push(`delete ${args.baseRevision}`); return { file: args.file }; },
    },
  });
  await assert.rejects(g.artidir.read("data/board.json"), { reason: "not_found" });
  await g.artidir.save("data/board.json", {});
  await g.artidir.remove("data/board.json");
  await g.artidir.save("data/board.json", {});
  assert.deepEqual(saved, [null, "delete sha256:c", null]);
});

test("a save or remove kept as a proposal leaves the file's base as it was", async () => {
  const saved = [];
  const g = guest({
    tools: {
      arti_save: (args) => { saved.push(args.baseRevision); return { file: args.file, proposal: "p-0123456789abcdef" }; },
      arti_delete: (args) => { saved.push(`delete ${args.baseRevision}`); return { file: args.file, proposal: "p-0123456789abcdef" }; },
    },
  });
  const kept = await g.artidir.save("data/board.json", { a: 1 });
  assert.equal(kept.proposal, "p-0123456789abcdef");
  await g.artidir.remove("data/board.json");
  await g.artidir.save("data/board.json", { a: 2 });
  assert.deepEqual(saved, ["sha256:r0", "delete sha256:r0", "sha256:r0"], "the file is still there, at its base");
});

test("a read by pointer that names nothing leaves what the client knows of the file", async () => {
  const saved = [];
  const g = guest({
    tools: {
      arti_read: (args) => args.pointer != null
        ? { isError: true, error: { reason: "not_found" } }
        : { file: args.file, content: { a: 1 }, encoding: "json", revision: "sha256:whole", state: "valid" },
      arti_save: (args) => { saved.push(args.baseRevision); return { file: args.file, revision: "sha256:next" }; },
    },
  });
  await g.artidir.read("data/x.json");
  await assert.rejects(g.artidir.read("data/x.json", { pointer: "/missing" }), { reason: "not_found" });
  await g.artidir.save("data/x.json", { a: 2 });
  assert.deepEqual(saved, ["sha256:whole"], "the save replaces the file it read, never creates it");
});

test("a remove waits for the file's pending save, and a save for its remove", async () => {
  const calls = [];
  const g = guest({
    tools: {
      arti_save: (args) => { calls.push(`save ${args.baseRevision}`); return { file: args.file, revision: "sha256:s1" }; },
      arti_delete: (args) => { calls.push(`delete ${args.baseRevision}`); return { file: args.file }; },
    },
  });
  await Promise.all([
    g.artidir.save("data/board.json", { v: 2 }),
    g.artidir.remove("data/board.json"),
    g.artidir.save("data/board.json", { v: 3 }),
  ]);
  assert.deepEqual(calls, ["save sha256:r0", "delete sha256:s1", "save null"]);
});

test("reads by pointer, many files, lists, opens, and links", async () => {
  const g = guest({
    tools: {
      arti_read: (args) => ({ file: args.file, content: 1, encoding: "json", revision: "sha256:whole", state: "valid", pointer: args.pointer }),
      arti_read_many: (args) => ({ files: [{ file: "data/a.md", content: "a", encoding: "utf8", revision: "sha256:a", state: "valid" }], truncated: false, glob: args.glob, cursor: args.cursor }),
      arti_list: (args) => ({ entries: [], truncated: false, glob: args.glob }),
      arti_open: (args) => ({ ref: `${args.app}/${args.file}` }),
    },
  });
  assert.equal((await g.artidir.read("data/x.json", { pointer: "/a" })).pointer, "/a");
  const many = await g.artidir.readMany({ glob: "data/*.md" }, "2");
  assert.equal(many.glob, "data/*.md");
  assert.equal(many.cursor, "2");
  assert.equal((await g.artidir.list("attachments/**")).glob, "attachments/**");
  assert.equal((await g.artidir.open("data/a.md")).ref, "main:apps/tasks/data/a.md");
  await g.artidir.openLink("https://example.com");
  assert.equal(g.sent.at(-1).method, "ui/open-link");
  assert.deepEqual(g.sent.at(-1).params, { url: "https://example.com" });
});

test("messages from anything but the parent are ignored", async () => {
  const g = guest({ answerInitialize: false });
  const pending = g.artidir.connect();
  const id = g.sent[0].id;
  g.deliver({ jsonrpc: "2.0", id, result: { protocolVersion: "x", hostCapabilities: {}, hostContext: {} } }, { other: true });
  let settled = false;
  pending.then(() => { settled = true; });
  await tick();
  assert.equal(settled, false, "a forged answer from another frame");
});

test("the artidir extension: changes, stale files, and dirty state", async () => {
  const changed = [];
  const g = guest({ capabilities: { experimental: { "artidir/live": {}, "artidir/dirty": {} } } });
  g.artidir.onChange((file) => changed.push(`changed ${file}`));
  g.artidir.onStale((file) => changed.push(`stale ${file}`));
  g.deliver({ jsonrpc: "2.0", method: "notifications/artidir/changed", params: { file: "data/a.json", revision: "sha256:x" } });
  g.deliver({ jsonrpc: "2.0", method: "notifications/artidir/changed", params: { dir: "data/notes" } });
  g.deliver({ jsonrpc: "2.0", method: "notifications/artidir/stale", params: { file: "data/a.json", revision: null } });
  g.deliver({ jsonrpc: "2.0", method: "notifications/artidir/stale", params: { dir: "data/notes" } });
  assert.deepEqual(changed, ["changed data/a.json", "changed data/notes", "stale data/a.json", "stale data/notes"]);
  g.artidir.setDirty(true);
  await wait(5);
  assert.deepEqual(g.sent.at(-1), { jsonrpc: "2.0", method: "notifications/artidir/dirty", params: { dirty: true } });
  assert.equal(g.artidir.supports("artidir/live"), true);
  const plain = guest();
  plain.artidir.setDirty(true);
  await wait(5);
  assert.ok(!methods(plain.sent).includes("notifications/artidir/dirty"), "a host without the extension");
  assert.equal(plain.artidir.supports("artidir/dirty"), false);
});

test("a bound folder is read by its request's name, a file or a folder at a time", async () => {
  const calls = [];
  const answer = (name) => (args) => {
    calls.push([name, args]);
    return { folder: args.folder, file: args.file, content: "x", revision: "sha256:theirs", files: [], entries: [] };
  };
  const g = guest({
    capabilities: { experimental: { "artidir/folders": {} } },
    tools: { arti_read: answer("arti_read"), arti_read_many: answer("arti_read_many"), arti_list: answer("arti_list") },
  });
  const labs = g.artidir.folder("labs");
  assert.equal(labs.name, "labs");
  assert.equal((await labs.read("a/data/status.json")).folder, "labs");
  await labs.read("a/data/status.json", { pointer: "/rows/0" });
  await labs.readMany(["a/data/status.json", "b/data/status.json"]);
  await labs.readMany(["c.json"], "2");
  await labs.list();
  await labs.list("a/data", "status.json");
  const app = STATE.app;
  assert.deepEqual(calls, [
    ["arti_read", { file: "a/data/status.json", folder: "labs", app }],
    ["arti_read", { file: "a/data/status.json", pointer: "/rows/0", folder: "labs", app }],
    ["arti_read_many", { files: ["a/data/status.json", "b/data/status.json"], folder: "labs", app }],
    ["arti_read_many", { files: ["c.json"], folder: "labs", cursor: "2", app }],
    ["arti_list", { folder: "labs", app }],
    ["arti_list", { dir: "a/data", folder: "labs", cursor: "status.json", app }],
  ]);
});

test("a bound folder's file never stands for the app's own file of the same rel", async () => {
  const bases = [];
  const g = guest({
    capabilities: { experimental: { "artidir/folders": {}, "artidir/live": {} } },
    tools: {
      arti_read: (args) => ({ file: args.file, content: {}, revision: args.folder ? "sha256:theirs" : "sha256:own" }),
      arti_read_many: (args) => ({ files: args.files.map((file) => ({ folder: args.folder, file, revision: "sha256:theirs" })) }),
      arti_save: (args) => {
        bases.push(args.baseRevision);
        return { file: args.file, revision: "sha256:saved" };
      },
    },
  });
  const labs = g.artidir.folder("labs");
  await g.artidir.read("data/board.json");
  await labs.read("data/board.json");
  await labs.readMany(["data/board.json"]);
  await g.artidir.save("data/board.json", {});
  assert.deepEqual(bases, ["sha256:own"], "the save's base is the app's own revision");

  const heard = [];
  g.artidir.onChange((file) => heard.push(`own ${file}`));
  g.artidir.onStale((file) => heard.push(`own stale ${file}`));
  labs.onChange((file, params) => heard.push(`labs ${file} ${params.folder}`));
  labs.onStale((file) => heard.push(`labs stale ${file}`));
  g.artidir.folder("labs").onChange((file) => heard.push(`labs again ${file}`));
  g.artidir.folder("other").onChange((file) => heard.push(`other ${file}`));
  const note = (method, params) => g.deliver({ jsonrpc: "2.0", method: `notifications/artidir/${method}`, params });
  note("changed", { folder: "labs", file: "data/board.json", revision: "sha256:n" });
  note("changed", { file: "data/board.json", revision: "sha256:n" });
  note("stale", { folder: "labs", dir: "data" });
  note("changed", { folder: "unknown", file: "x.json", revision: null });
  assert.deepEqual(heard, [
    "labs data/board.json labs",
    "labs again data/board.json",
    "own data/board.json",
    "labs stale data",
  ]);
});

test("a page edits, makes, and removes a file in a folder it may write in, each on what it last saw", async () => {
  const calls = [];
  const answer = (name) => (args) => {
    calls.push([name, args.file, args.folder, args.baseRevision]);
    return { folder: args.folder, file: args.file, revision: `sha256:${calls.length}` };
  };
  const g = guest({
    state: { ...STATE, folders: [{ name: "notes", granted: true, writable: true }, { name: "labs", granted: true }] },
    capabilities: { experimental: { "artidir/folders": {} } },
    tools: {
      arti_read: (args) => {
        if (args.file === "gone.md") throw { reason: "not_found" };
        return { file: args.file, content: "x", revision: "sha256:read" };
      },
      arti_save: answer("arti_save"),
      arti_delete: answer("arti_delete"),
    },
  });
  const notes = g.artidir.folder("notes");
  assert.equal(await notes.writable(), true);
  assert.equal(await g.artidir.folder("labs").writable(), false, "a folder it only reads");
  await notes.read("today.md");
  await Promise.all([notes.saveText("today.md", "a"), notes.saveText("today.md", "b")]);
  await notes.remove("today.md");
  await notes.save("new.json", {});
  await g.artidir.saveText("today.md", "the app's own");
  await g.artidir.folder("labs").saveText("today.md", "another folder's");
  assert.deepEqual(calls, [
    ["arti_save", "today.md", "notes", "sha256:read"],
    ["arti_save", "today.md", "notes", "sha256:1"],
    ["arti_delete", "today.md", "notes", "sha256:2"],
    ["arti_save", "new.json", "notes", null],
    ["arti_save", "today.md", undefined, null],
    ["arti_save", "today.md", "labs", null],
  ]);
});

test("reading a folder's files for a list is not seeing what another program wrote in one being edited", async () => {
  let disk = "sha256:read";
  const bases = [];
  const g = guest({
    state: { ...STATE, folders: [{ name: "notes", granted: true, writable: true }] },
    capabilities: { experimental: { "artidir/folders": {} } },
    tools: {
      arti_read: (args) => ({ file: args.file, content: "x", revision: disk }),
      arti_read_many: (args) => ({ files: args.files.map((file) => ({ file, content: "y", revision: disk })), truncated: false }),
      arti_save: (args) => {
        bases.push(args.baseRevision);
        if (args.baseRevision !== disk) return { isError: true, error: { reason: args.baseRevision ? "conflict" : "exists" } };
        return { file: args.file, revision: disk };
      },
    },
  });
  const notes = g.artidir.folder("notes");
  await notes.read("today.md");
  disk = "sha256:theirs";
  await notes.readMany(["today.md", "other.md"]);
  await assert.rejects(notes.saveText("today.md", "mine"), (error) => error.reason === "conflict");
  await assert.rejects(notes.saveText("other.md", "mine"), (error) => error.reason === "exists");
  await notes.read("today.md");
  await notes.saveText("today.md", "mine");
  assert.deepEqual(bases, ["sha256:read", null, "sha256:theirs"]);
});

test("where the host binds no folder a call is refused without being sent", async () => {
  for (const host of ["desktop", "mcp"]) {
    const g = guest({ host, tools: { arti_read: () => ({ content: "the app's own file" }) } });
    const labs = g.artidir.folder("labs");
    const calls = [
      labs.read("data/board.json"), labs.readMany(["data/board.json"]), labs.list(),
      labs.save("data/board.json", {}), labs.saveText("data/board.json", "{}"), labs.remove("data/board.json"),
    ];
    for (const call of calls) {
      await assert.rejects(call, (error) => error.reason === "unsupported");
    }
    assert.equal(await labs.granted(), false);
    assert.equal(await labs.writable(), false);
    assert.ok(!methods(g.sent).includes("tools/call"), "nothing was asked of the host");
    assert.equal(g.artidir.supports("artidir/folders"), false);
  }
});

test("a file of a bound folder opens by its name only where the host opens one", async () => {
  const calls = [];
  const open = (args) => {
    calls.push(args);
    return { folder: args.folder, file: args.file };
  };
  const g = guest({
    capabilities: { experimental: { "artidir/folders": {}, "artidir/folder-open": {} } },
    tools: { arti_open: open },
  });
  assert.deepEqual(await g.artidir.folder("labs").open("notes/today.md"), { folder: "labs", file: "notes/today.md" });
  assert.deepEqual(calls, [{ file: "notes/today.md", folder: "labs", app: STATE.app }]);
  assert.equal(g.artidir.supports("artidir/folder-open"), true);

  const older = guest({ capabilities: { experimental: { "artidir/folders": {} } }, tools: { arti_open: open } });
  await assert.rejects(older.artidir.folder("labs").open("notes/today.md"), (error) => error.reason === "unsupported");
  assert.ok(!methods(older.sent).includes("tools/call"), "a host that binds but does not open is not asked");
  assert.equal(calls.length, 1);
});

test("the file a bound folder shows is said only where the host offers to edit it", async () => {
  const g = guest({ capabilities: { experimental: { "artidir/folders": {}, "artidir/folder-edit": {} } } });
  await g.artidir.folder("labs").granted();
  assert.equal(g.artidir.folder("labs").show("notes/today.md"), undefined, "it answers nothing");
  g.artidir.folder("labs").show(null);
  await tick();
  const said = g.sent.filter((m) => m.method === "notifications/artidir/showing");
  assert.deepEqual(said.map((m) => m.params), [{ folder: "labs", file: "notes/today.md" }, {}]);
  assert.ok(said.every((m) => !("id" in m)), "a notification");

  const older = guest({ capabilities: { experimental: { "artidir/folders": {}, "artidir/folder-open": {} } } });
  await older.artidir.folder("labs").granted();
  older.artidir.folder("labs").show("notes/today.md");
  await tick();
  assert.ok(!methods(older.sent).includes("notifications/artidir/showing"), "a host that offers no pencil is told nothing");
});

test("an offer is said only where the host sends, and a page that offers nothing withdraws it", async () => {
  const g = guest({ capabilities: { experimental: { "artidir/offer": {} } } });
  await g.artidir.connect();
  assert.equal(g.artidir.offer("Buy milk\n"), undefined, "it answers nothing");
  g.artidir.offer(42);
  g.artidir.offer();
  await tick();
  const said = g.sent.filter((m) => m.method === "notifications/artidir/offer");
  assert.deepEqual(said.map((m) => m.params), [{ text: "Buy milk\n" }, { text: "42" }, {}]);
  assert.ok(said.every((m) => !("id" in m)), "a notification");

  const older = guest();
  await older.artidir.connect();
  older.artidir.offer("Buy milk");
  await tick();
  assert.ok(!methods(older.sent).includes("notifications/artidir/offer"), "a host that sends nothing is told nothing");
});

test("a request with a key goes through the host that sends one, by the app's own name for the key", async () => {
  const calls = [];
  const answer = { status: 200, type: "application/json", body: "{\"summary\":\"ok\"}" };
  const g = guest({
    capabilities: { experimental: { "artidir/send": {} } },
    tools: {
      arti_send: (args) => {
        calls.push(args);
        return calls.length === 1 ? answer : { isError: true, error: { reason: "forbidden", detail: "not_granted" } };
      },
    },
  });
  const request = { method: "POST", path: "/v1/summarize", headers: { "Content-Type": "application/json" }, body: "{}" };
  assert.deepEqual(await g.artidir.send("summaries", request), answer, "the service's answer, as the host gives it");
  await assert.rejects(
    g.artidir.send("summaries", { method: "GET", path: "/v1/usage", app: "main:apps/other", key: "other", folder: "labs" }),
    (e) => e.reason === "forbidden" && e.detail === "not_granted",
  );
  assert.deepEqual(plain(calls), [
    { ...request, key: "summaries", app: STATE.app },
    { method: "GET", path: "/v1/usage", key: "summaries", app: STATE.app },
  ], "the request's four members go, and the app's own name for the key, and nothing else the page passes");
  assert.deepEqual(
    g.posted.filter((m) => m.method === "tools/call").map((m) => Object.keys(m.params.arguments).sort()),
    [["app", "body", "headers", "key", "method", "path"], ["app", "key", "method", "path"]],
    "a member the page gave none of is not posted",
  );
  assert.equal(request.key, undefined, "the page's own object is left as it was");
  const reads = {};
  const fickle = {};
  for (const [member, value] of [["method", "GET"], ["path", "/v1/usage"]]) {
    Object.defineProperty(fickle, member, {
      enumerable: true,
      get() {
        reads[member] = (reads[member] || 0) + 1;
        return reads[member] === 1 ? value : undefined;
      },
    });
  }
  await assert.rejects(g.artidir.send("summaries", fickle), (e) => e.reason === "forbidden");
  const last = g.posted.filter((m) => m.method === "tools/call").at(-1).params.arguments;
  assert.deepEqual(
    [last.method, last.path, reads],
    ["GET", "/v1/usage", { method: 1, path: 1 }],
    "each member is read once: a getter that answers once is posted as it answered",
  );
  for (const key of [undefined, null, 1, { name: "summaries" }]) {
    await assert.rejects(g.artidir.send(key, request), (e) => e.reason === "invalid_params");
  }
  assert.equal(calls.length, 3, "a key that is not a name is refused before the host is asked");

  const older = guest({ tools: { arti_send: () => answer } });
  await assert.rejects(older.artidir.send("summaries", request), (e) => e.reason === "unsupported");
  assert.ok(!older.sent.some((m) => m.method === "tools/call"), "refused before the host is asked");
});

test("granted says whether the user bound the request", async () => {
  const before = STATE.folders;
  STATE.folders = [{ name: "labs", granted: true }, { name: "notes", granted: false }];
  try {
    const g = guest({ capabilities: { experimental: { "artidir/folders": {} } } });
    assert.equal(await g.artidir.folder("labs").granted(), true);
    assert.equal(await g.artidir.folder("notes").granted(), false);
    assert.equal(await g.artidir.folder("absent").granted(), false);
    const elsewhere = guest({ host: "mcp" });
    assert.equal(await elsewhere.artidir.folder("labs").granted(), false, "no host but the desktop binds");
  } finally {
    if (before === undefined) delete STATE.folders;
    else STATE.folders = before;
  }
});

const WAITS = { "artidir/waiting": {} };
const listed = (n) => ({ apps: [{ app: "main:apps/alpha", items: [{ id: `run-${n}` }], mayAnswer: false }], truncated: false });

test("the list of what waits is refused without being sent where the host gives none", async () => {
  for (const host of ["desktop", "mcp"]) {
    const g = guest({ host, tools: { arti_waiting: () => listed(1) } });
    const heard = [];
    await assert.rejects(g.artidir.waiting((list, error) => heard.push([list, error])), (error) => error.reason === "unsupported");
    g.deliver({ jsonrpc: "2.0", method: "notifications/artidir/changed", params: { catalog: "waiting" } });
    await wait(5);
    assert.ok(!methods(g.sent).includes("tools/call"), "nothing was asked of the host");
    assert.deepEqual(heard.map(([list, error]) => [list, error.reason]), [[null, "unsupported"]]);
  }
});

test("the list is read with arti_waiting, and its handler hears it again on each change of the list alone", async () => {
  let n = 0;
  const calls = [];
  const g = guest({
    capabilities: { experimental: WAITS },
    tools: {
      arti_waiting: (args) => {
        calls.push(args);
        n += 1;
        return n === 4 ? { isError: true, error: { reason: "forbidden", detail: "not_granted" } } : listed(n);
      },
    },
  });
  const heard = [];
  const data = [];
  g.artidir.onChange((file) => data.push(file));
  g.artidir.onStale((file) => data.push(file));
  assert.deepEqual(plain(await g.artidir.waiting((list, error) => heard.push(list ? list.apps[0].items[0].id : error.reason))), listed(1));
  assert.deepEqual(calls, [{ app: STATE.app }], "it names its own app and nothing else");
  changed(g, { catalog: "waiting" });
  await until(() => heard.length === 1);
  changed(g, { catalog: "waiting" }, "stale");
  await until(() => heard.length === 2);
  changed(g, { file: "data/board.json", revision: "sha256:x" });
  changed(g, { catalog: "agents" });
  for (const name of ["constructor", "toString", "__proto__", "hasOwnProperty"]) changed(g, { catalog: name });
  await wait(5);
  assert.deepEqual(heard, ["run-2", "run-3"], "a change of the app's data or another list is not the list's");
  assert.deepEqual(data, ["data/board.json"], "a change of the list is not the app's data");
  changed(g, { catalog: "waiting" });
  await until(() => heard.length === 3);
  assert.equal(heard[2], "forbidden", "a read that fails is heard as null and why");
});

test("after changes close together, only the newest read of the list reaches its handlers", async () => {
  const pending = [];
  const g = guest({
    capabilities: { experimental: WAITS },
    tools: {
      // A read a change starts answers when the test says; the read
      // `waiting()` makes itself answers at once.
      arti_waiting: () => (pending.waiting ? new Promise((resolve) => pending.push(resolve)) : listed(1)),
    },
  });
  const heard = [];
  const id = (list, error) => (list ? list.apps[0].items[0].id : error.reason);
  await g.artidir.waiting((list, error) => heard.push(id(list, error)));
  pending.waiting = true;
  changed(g, { catalog: "waiting" });
  changed(g, { catalog: "waiting" });
  await until(() => pending.length === 2);
  pending[1](listed(3));
  await until(() => heard.length === 1);
  pending[0](listed(2));
  await wait(5);
  assert.deepEqual(heard, ["run-3"], "an older answer that comes later is dropped");

  pending.waiting = false;
  await g.artidir.waiting((list, error) => heard.push(`also ${id(list, error)}`));
  pending.waiting = true;
  changed(g, { catalog: "waiting" });
  changed(g, { catalog: "waiting" });
  await until(() => pending.length >= 4);
  await wait(5);
  assert.equal(pending.length, 4, "one read for each change, whatever the handlers");
  pending[3](listed(5));
  await until(() => heard.length === 3);
  pending[2]({ isError: true, error: { reason: "forbidden", detail: "not_granted" } });
  await wait(5);
  assert.deepEqual(heard.slice(1), ["run-5", "also run-5"], "and so is an older failure");
});

test("open takes a file of the app, or another artifact by its Ref", async () => {
  const calls = [];
  const g = guest({ tools: { arti_open: (args) => (calls.push(args), { ref: args.ref || `${args.app}/${args.file}` }) } });
  assert.equal((await g.artidir.open({ ref: "main:apps/alpha" })).ref, "main:apps/alpha");
  assert.equal((await g.artidir.open("data/a.md")).ref, "main:apps/tasks/data/a.md");
  assert.deepEqual(calls, [{ ref: "main:apps/alpha", app: STATE.app }, { file: "data/a.md", app: STATE.app }]);
});

test("a teardown is answered once every handler has flushed, and at once without one", async () => {
  const bare = guest();
  bare.deliver({ jsonrpc: "2.0", id: "artidir-host-1", method: "ui/resource-teardown", params: { reason: "closed" } });
  await tick();
  assert.deepEqual(bare.sent.at(-1), { jsonrpc: "2.0", id: "artidir-host-1", result: {} });

  const g = guest();
  const flushed = [];
  let finish;
  g.artidir.onTeardown(() => new Promise((resolve) => { finish = resolve; }).then(() => flushed.push("slow")));
  g.artidir.onTeardown(() => { flushed.push("quick"); });
  g.artidir.onTeardown(() => { throw new Error("a handler that fails"); });
  g.deliver({ jsonrpc: "2.0", id: 7, method: "ui/resource-teardown", params: { reason: "closed" } });
  await tick();
  assert.ok(!g.sent.some((m) => m.id === 7), "not before the slow handler is done");
  finish();
  await wait(5);
  assert.deepEqual(flushed, ["quick", "slow"]);
  assert.deepEqual(g.sent.at(-1), { jsonrpc: "2.0", id: 7, result: {} }, "a failing handler does not hold it");
  g.deliver({ jsonrpc: "2.0", id: 8, method: "ui/resource-teardown", params: {} }, { other: true });
  await tick();
  assert.ok(!g.sent.some((m) => m.id === 8), "only the parent asks");
});

test("in the desktop host the reporter posts log notifications at once, capped and rate-limited", () => {
  const g = guest();
  g.fire("error", { message: "boom at startup, a long message", filename: "app.html", lineno: 7 });
  g.fire("unhandledrejection", { reason: { message: "nope" } });
  g.fire("securitypolicyviolation", { violatedDirective: "connect-src", blockedURI: "https://x" });
  g.fire("error", { message: "dropped: above the rate" });
  const logs = g.sent.filter((m) => m.method === "notifications/artidir/log");
  assert.equal(logs.length, 3);
  assert.deepEqual(logs[0].params, { level: "error", message: "boom at startup,", source: "app.html", line: 7 });
  assert.equal(logs[2].params.level, "warning");
  assert.ok(!methods(g.sent).includes("ui/initialize"), "before any session");
});

test("in an MCP Apps host the reporter opens a session only when none opened in time", async () => {
  const logged = [];
  const g = guest({ host: "mcp", tools: { arti_log: (args) => { logged.push(args); return {}; } } });
  g.fire("error", { message: "failed while loading" });
  assert.ok(!methods(g.sent).includes("notifications/artidir/log"), "notifications are dropped there");
  await wait(LIMITS.ReporterConnectMs + 20);
  assert.equal(methods(g.sent)[0], "ui/initialize");
  assert.deepEqual(logged, [{ level: "error", message: "failed while loa", app: STATE.app }]);
  const call = g.sent.find((m) => m.params && m.params.name === "arti_log");
  assert.ok(call.id.startsWith("artidir-log-"));
});

test("in an MCP Apps host the reporter uses a session another client opened and never opens its own", async () => {
  const logged = [];
  const g = guest({ host: "mcp", tools: { arti_log: (args) => { logged.push(args); return {}; } } });
  // Another client in the frame opens the session; its answer reaches every
  // listener. Its InitialState comes later than the reporter's wait.
  g.deliver({ jsonrpc: "2.0", id: "sdk-1", result: { protocolVersion: "2026-01-26", hostCapabilities: {}, hostContext: {} } });
  g.fire("error", { message: "later" });
  await wait(LIMITS.ReporterConnectMs + 20);
  assert.ok(!methods(g.sent).includes("ui/initialize"), "it never opens a second session");
  assert.deepEqual(logged, []);
  g.deliver({ jsonrpc: "2.0", method: "ui/notifications/tool-result", params: { structuredContent: STATE } });
  await tick();
  assert.deepEqual(logged, [{ level: "error", message: "later", app: STATE.app }]);
});

// The outbox (spec/bridge.md §8) against an app folder kept as a host keeps it.
const MANIFEST = { arti: 2, outbox: { folder: "outbox", receipts: "receipts.json" }, waiting: { file: "waiting.json" } };
const LIVE = { experimental: { "artidir/live": {} } };
const AT = "2026-12-19T10:15:00+03:00";
const RFC3339 = /^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]+)?(Z|[+-][0-9]{2}:[0-9]{2})$/;

/** An app's files: reads, creates that never replace, and saves and deletes under a revision. */
function disk(files) {
  let n = 0;
  const at = new Map();
  const calls = [];
  const put = (file, content, state = "valid") => {
    const revision = `sha256:d${++n}`;
    at.set(file, { content, revision, state });
    return revision;
  };
  for (const [file, content] of Object.entries(files)) put(file, content);
  const found = (file) => ({ file, content: at.get(file).content, encoding: "json", revision: at.get(file).revision, state: at.get(file).state });
  const refuse = (reason) => ({ isError: true, error: { reason } });
  const tools = {
    arti_read: ({ file }) => {
      calls.push(["read", file]);
      return at.has(file) ? found(file) : refuse("not_found");
    },
    arti_read_many: ({ files }) => {
      calls.push(["readMany", ...files]);
      return { files: files.map((file) => (at.has(file) ? found(file) : { file, error: "not_found" })), truncated: false };
    },
    arti_save: ({ file, data, baseRevision }) => {
      calls.push(["save", file, baseRevision]);
      const was = at.get(file);
      if (baseRevision === null && was) return refuse("exists");
      if (baseRevision !== null && (!was || was.revision !== baseRevision)) return refuse(was ? "conflict" : "not_found");
      return { file, revision: put(file, data) };
    },
    arti_delete: ({ file, baseRevision }) => {
      calls.push(["delete", file, baseRevision]);
      const was = at.get(file);
      if (!was) return refuse("not_found");
      if (was.revision !== baseRevision) return refuse("conflict");
      at.delete(file);
      return { file };
    },
  };
  const listed = (...names) => ({
    ...STATE,
    files: names.map((file) => ({ file, revision: at.get(file).revision, state: "valid", writable: true })),
  });
  return { at, calls, put, tools, listed, of: (op) => calls.filter((c) => c[0] === op) };
}

// What the client made in its own realm, as plain values of this one.
const plain = (value) => JSON.parse(JSON.stringify(value));
const changed = (g, params, method = "changed") => g.deliver({ jsonrpc: "2.0", method: `notifications/artidir/${method}`, params });
const expectedAnswer = (id, digest) => `a-${createHash("sha256").update(`${id}\0${digest}`, "utf8").digest("hex").slice(0, 32)}`;

test("outbox() is null when the manifest names no outbox", async () => {
  const manifests = [
    {},
    { "arti.json": { arti: 2 } },
    { "arti.json": { arti: 2, waiting: { file: "waiting.json" } } },
    { "arti.json": "{ not JSON" },
  ];
  for (const files of manifests) {
    const d = disk(files);
    const g = guest({ tools: d.tools });
    assert.equal(await g.artidir.outbox(), null, JSON.stringify(files));
    assert.deepEqual(d.calls, [["read", "arti.json"]], "it reads the manifest, and nothing else");
  }
  // A standalone page reads only itself, and has no manifest.
  const page = guest({ tools: { arti_read: () => ({ isError: true, error: { reason: "forbidden" } }) } });
  assert.equal(await page.artidir.outbox(), null);
  // Another failure is the caller's, and a later call reads again.
  let reads = 0;
  const busy = guest({ tools: { arti_read: () => (++reads === 1 ? { isError: true, error: { reason: "busy" } } : disk({ "arti.json": MANIFEST }).tools.arti_read({ file: "arti.json" })) } });
  await assert.rejects(busy.artidir.outbox(), { reason: "busy" });
  assert.ok(await busy.artidir.outbox());
});

test("ask creates one file in the outbox, never over another, and resolves to its id", async () => {
  const d = disk({ "arti.json": MANIFEST });
  const g = guest({ tools: d.tools });
  const box = await g.artidir.outbox();
  assert.equal(await g.artidir.outbox(), box, "one box for the page");
  const id = await box.ask("message", { text: "Run the tests again", version: 9, id: "mine", kind: "other" });
  assert.match(id, /^[a-z0-9][a-z0-9-]{0,63}$/);
  const file = `data/outbox/${id}.json`;
  const saved = d.at.get(file).content;
  assert.deepEqual(Object.keys(saved), ["version", "id", "at", "kind", "text"], "the envelope first, and the format's");
  assert.deepEqual({ ...saved, at: "" }, { version: 1, id, at: "", kind: "message", text: "Run the tests again" });
  assert.match(saved.at, RFC3339);
  assert.deepEqual(d.of("save"), [["save", file, null]], "a create");
  const again = await box.ask("run");
  assert.notEqual(again, id);
  assert.deepEqual(d.at.get(`data/outbox/${again}.json`).content.kind, "run");
});

test("an answer is named by its item's id and digest, as spec/format.md §3.5 names it", async () => {
  const d = disk({ "arti.json": MANIFEST });
  const g = guest({ tools: d.tools });
  const box = await g.artidir.outbox();
  // The two vectors of spec/format.md §3.5.
  const run = { id: "run-42", digest: "sha256:9f2c", since: AT, title: "Run cargo test", kind: "allow" };
  assert.equal(await box.answer(run, { allow: true }), "a-72449e00c33658fb97246f6bf6663dd5");
  assert.equal(await box.answer({ id: "سؤال 1", digest: "v2", kind: "text" }, { text: "نعم" }), "a-29bf18dfb2a28e8090b21c4634cda9ad");
  const saved = d.at.get("data/outbox/a-72449e00c33658fb97246f6bf6663dd5.json").content;
  assert.deepEqual(Object.keys(saved), ["version", "id", "at", "kind", "item", "digest", "allow"]);
  assert.deepEqual({ ...saved, at: "" }, {
    version: 1, id: "a-72449e00c33658fb97246f6bf6663dd5", at: "", kind: "answer", item: "run-42", digest: "sha256:9f2c", allow: true,
  });
  assert.match(saved.at, RFC3339);
  // What the item asks changed: another answer, in another file.
  assert.equal(await box.answer({ ...run, digest: "sha256:aa01" }, { allow: false }), expectedAnswer("run-42", "sha256:aa01"));
  const choice = await box.answer({ id: "pick", digest: "1", kind: "choose" }, { choice: ["b"], item: "forged" });
  assert.deepEqual(d.at.get(`data/outbox/${choice}.json`).content.item, "pick", "the item is the one answered");
});

test("the answer's id is SHA-256 across the bounds of a block, in any script", async () => {
  const d = disk({ "arti.json": MANIFEST });
  const g = guest({ tools: d.tools });
  const box = await g.artidir.outbox();
  // The id, a zero byte, and the digest: 1 + 1 + n bytes, around 55, 56, and
  // 64 (one block or two) and 119, 120, and 128 (two or three).
  const inputs = [];
  for (const total of [2, 54, 55, 56, 57, 63, 64, 65, 118, 119, 120, 121, 127, 128, 129]) inputs.push(["q", "d".repeat(total - 2)]);
  inputs.push(["سؤال طويل ".repeat(12), "🙂 digest ".repeat(9)], ["é", "€"]);
  // A word of the digest that begins with a zero, which hexadecimal must keep.
  let k = 0;
  while (!/^(0|.{8}0|.{16}0|.{24}0)/.test(expectedAnswer("z", `${k}`).slice(2))) k++;
  inputs.push(["z", `${k}`]);
  for (const [id, digest] of inputs) {
    assert.equal(await box.answer({ id, digest }, { allow: true }), expectedAnswer(id, digest), `${id.length} and ${digest.length}`);
  }
});

test("a second answer to one item at one digest resolves false and writes nothing", async () => {
  const run = { id: "run-42", digest: "sha256:9f2c", kind: "allow" };
  const file = "data/outbox/a-72449e00c33658fb97246f6bf6663dd5.json";
  // Another window answered before the page opened: InitialState lists the file.
  const d = disk({ "arti.json": MANIFEST, [file]: { version: 1, id: "a-72449e00c33658fb97246f6bf6663dd5", at: AT, kind: "answer", item: "run-42", digest: "sha256:9f2c", allow: true } });
  const g = guest({ tools: d.tools, state: d.listed(file) });
  const box = await g.artidir.outbox();
  assert.equal(await box.answer(run, { allow: false }), false);
  assert.deepEqual(d.of("save"), [["save", file, null]], "a create, never a replace");
  assert.equal(d.at.get(file).content.allow, true, "the first answer stands");

  // Answered here, then again.
  const asked = { id: "deploy", digest: "3", kind: "allow" };
  const id = await box.answer(asked, { allow: true });
  assert.equal(await box.answer(asked, { allow: false }), false);
  assert.equal(d.at.get(`data/outbox/${id}.json`).content.allow, true);

  // Settled and removed: the receipts hold its id, so it is not made again.
  d.at.delete(`data/outbox/${id}.json`);
  d.put("data/receipts.json", { version: 1, items: [{ id, status: "done", at: AT }] });
  const saves = d.of("save").length;
  assert.equal(await box.answer(asked, { allow: false }), false);
  assert.equal(d.of("save").length, saves, "nothing written");
  assert.ok(!d.at.has(`data/outbox/${id}.json`));
});

test("onReceipts and onWaiting give the items now and on each change", async () => {
  const wait1 = { id: "run-42", digest: "sha256:9f2c", since: AT, title: "Run cargo test", kind: "allow" };
  const d = disk({ "arti.json": MANIFEST, "data/waiting.json": { version: 1, items: [wait1] } });
  const g = guest({ tools: d.tools, capabilities: LIVE });
  const box = await g.artidir.outbox();
  const receipts = [];
  const waiting = [];
  box.onReceipts((items) => receipts.push(items));
  box.onWaiting((items) => waiting.push(items));
  await wait(5);
  assert.deepEqual(plain(receipts), [[]], "no receipts file yet: none");
  assert.deepEqual(plain(waiting), [[wait1]]);

  // The agent writes the receipts, and the host says so.
  const done = { id: "k3f9", status: "done", at: AT };
  const revision = d.put("data/receipts.json", { version: 1, items: [done] });
  changed(g, { file: "data/receipts.json", revision });
  await wait(5);
  assert.deepEqual(plain(receipts), [[], [done]]);
  // A change elsewhere, or a notice of the revision already given, gives nothing.
  changed(g, { file: "data/board.json", revision: "sha256:x" });
  changed(g, { file: "data/receipts.json", revision });
  await wait(5);
  assert.equal(receipts.length, 2);

  // While the page holds unsaved input a change comes as stale, and a
  // folder's change covers the files in it.
  changed(g, { file: "data/waiting.json", revision: d.put("data/waiting.json", { version: 1, items: [] }) }, "stale");
  await wait(5);
  d.put("data/waiting.json", { version: 1, items: [wait1] });
  changed(g, { dir: "data" });
  await wait(5);
  // A waiting file that is not its shape, or is gone, gives none.
  d.put("data/waiting.json", { version: 1, items: [{ id: "x" }] }, "schema_mismatch");
  changed(g, { file: "data/waiting.json", revision: null });
  await wait(5);
  d.at.delete("data/waiting.json");
  changed(g, { file: "data/waiting.json", revision: null });
  await wait(5);
  assert.deepEqual(plain(waiting), [[wait1], [], [wait1], [], []]);
  assert.equal(receipts.length, 2, "the receipts did not change");

  // A handler added later hears what is there now.
  const later = [];
  box.onReceipts((items) => later.push(items));
  await wait(5);
  assert.deepEqual(plain(later), [[done]]);
  assert.equal(receipts.length, 2);
});

test("a read of the receipts that returns late never stands for a newer one", async () => {
  const first = { id: "k3f9", status: "pending", at: AT };
  const then = { id: "k3f9", status: "done", at: AT };
  const d = disk({ "arti.json": MANIFEST, "data/receipts.json": { version: 1, items: [first] } });
  let release = null;
  const tools = {
    ...d.tools,
    arti_read: (args) => {
      const out = d.tools.arti_read(args);
      if (args.file !== "data/receipts.json" || release) return out;
      return new Promise((resolve) => { release = () => resolve(out); });
    },
  };
  const g = guest({ tools, capabilities: LIVE });
  const box = await g.artidir.outbox();
  const heard = [];
  box.onReceipts((items) => heard.push(items));
  await wait(5);
  changed(g, { file: "data/receipts.json", revision: d.put("data/receipts.json", { version: 1, items: [then] }) });
  await wait(5);
  release();
  await wait(10);
  assert.deepEqual(plain(heard), [[first], [then]], "the newest read is the last heard");
});

test("an outbox with no receipts or waiting file answers by its file alone", async () => {
  const d = disk({ "arti.json": { arti: 2, outbox: { folder: "asks" } } });
  const g = guest({ tools: d.tools, capabilities: LIVE });
  const box = await g.artidir.outbox();
  const heard = [];
  box.onReceipts((items) => heard.push(["receipts", items]));
  box.onWaiting((items) => heard.push(["waiting", items]));
  await wait(5);
  assert.deepEqual(plain(heard.sort()), [["receipts", []], ["waiting", []]]);
  const item = { id: "q", digest: "1" };
  assert.equal(await box.answer(item, { text: "yes" }), expectedAnswer("q", "1"));
  assert.equal(await box.answer(item, { text: "no" }), false);
  assert.ok(d.at.has(`data/asks/${expectedAnswer("q", "1")}.json`));
  assert.deepEqual(d.calls.filter((c) => c[0] === "read").map((c) => c[1]), ["arti.json"], "no file is named to read");
});

test("after each read of the receipts, the settled outbox files are removed", async () => {
  const ask = (id) => ({ version: 1, id, at: AT, kind: "message", text: id });
  // One from before the page opened, which InitialState lists, and one still pending.
  const d = disk({ "arti.json": MANIFEST, "data/outbox/old.json": ask("old"), "data/outbox/waits.json": ask("waits") });
  const g = guest({ tools: d.tools, capabilities: LIVE, state: d.listed("data/outbox/old.json", "data/outbox/waits.json") });
  const box = await g.artidir.outbox();
  const mine = await box.ask("message", { text: "hi" });
  // One another window made since: the client holds no revision for it.
  d.put("data/outbox/theirs.json", ask("theirs"));
  box.onReceipts(() => {});
  await wait(5);
  assert.deepEqual(d.of("delete"), [], "nothing is settled");

  const settle = (status) => (id) => ({ id, status, at: AT });
  const revision = d.put("data/receipts.json", {
    version: 1,
    items: [
      settle("done")(mine), settle("failed")("old"), settle("expired")("theirs"),
      settle("pending")("waits"), settle("done")("gone"),
    ],
  });
  const revisions = Object.fromEntries([mine, "old", "theirs"].map((id) => [`data/outbox/${id}.json`, d.at.get(`data/outbox/${id}.json`).revision]));
  changed(g, { file: "data/receipts.json", revision });
  await wait(10);
  assert.deepEqual([...d.at.keys()].filter((f) => f.startsWith("data/outbox/")), ["data/outbox/waits.json"], "the pending one stays");
  assert.deepEqual(
    d.of("delete").sort(),
    Object.entries(revisions).map(([file, rev]) => ["delete", file, rev]).sort(),
    "each removed under the revision it has",
  );
  assert.deepEqual(d.of("readMany"), [["readMany", "data/outbox/theirs.json", "data/outbox/gone.json"]], "one read for what it did not know");
  assert.ok(d.at.has("data/receipts.json"), "the receipts are the agent's");

  // The next read of the receipts asks nothing again of what it removed or found gone.
  const before = d.calls.length;
  const next = d.put("data/receipts.json", { version: 1, items: [settle("done")("gone"), settle("done")(mine), settle("refused")("old")] });
  changed(g, { file: "data/receipts.json", revision: next });
  await wait(10);
  assert.deepEqual(d.calls.slice(before), [["read", "data/receipts.json"]]);
});

test("pruning sends one call at a time, and looks again for what it could not remove", async () => {
  const ask = (id) => ({ version: 1, id, at: AT, kind: "message", text: id });
  const listed = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"].map((id) => `data/outbox/${id}.json`);
  const d = disk({ "arti.json": MANIFEST, ...Object.fromEntries(listed.map((file) => [file, ask(file.slice(12, -5))])) });
  let inFlight = 0;
  let most = 0;
  let refused = false;
  let short = true;
  // A host that answers late, as a busy one does, and counts what waits.
  const late = (handler) => (args) => {
    most = Math.max(most, ++inFlight);
    return new Promise((resolve) => setTimeout(() => { inFlight--; resolve(handler(args)); }, 1));
  };
  const tools = {
    ...d.tools,
    arti_delete: late((args) => {
      if (args.file === "data/outbox/c.json" && !refused) {
        refused = true;
        return { isError: true, error: { reason: "unavailable" } };
      }
      return d.tools.arti_delete(args);
    }),
    // The first read of many gives fewer files than asked, as one that
    // stops at its budget does.
    arti_read_many: late((args) => {
      const out = d.tools.arti_read_many(short ? { files: args.files.slice(0, 1) } : args);
      if (short) short = false;
      return { ...out, truncated: true };
    }),
  };
  const g = guest({ tools, capabilities: LIVE, state: d.listed(...listed) });
  const box = await g.artidir.outbox();
  // Two another window made since: the client holds no revision for them.
  d.put("data/outbox/x.json", ask("x"));
  d.put("data/outbox/y.json", ask("y"));
  const ids = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "x", "y"];
  const settled = () => ({ version: 1, items: ids.map((id) => ({ id, status: "done", at: AT })) });
  box.onReceipts(() => {});
  const left = () => [...d.at.keys()].filter((f) => f.startsWith("data/outbox/")).sort();
  changed(g, { file: "data/receipts.json", revision: d.put("data/receipts.json", settled()) });
  // The last of them removes x: then only what failed is left.
  await until(() => !d.at.has("data/outbox/x.json") && inFlight === 0);
  await wait(10);
  assert.deepEqual(left(), ["data/outbox/c.json", "data/outbox/y.json"], "a refused delete, and a file the read did not reach");
  assert.equal(most, 1, "one call at a time");

  // The next read of the receipts finishes the job.
  changed(g, { file: "data/receipts.json", revision: d.put("data/receipts.json", settled()) });
  await until(() => left().length === 0 && inFlight === 0);
  assert.deepEqual(left(), []);
  assert.equal(most, 1);
  assert.ok(d.of("delete").every(([, , base]) => typeof base === "string"), "every delete under a revision");
});

test("once the state says edits wait, or a save or remove is kept as a proposal, the outbox removes nothing more", async () => {
  const ask = (id) => ({ version: 1, id, at: AT, kind: "message", text: id });
  const listed = ["a", "b", "c"].map((id) => `data/outbox/${id}.json`);
  const settled = () => ({ version: 1, items: ["a", "b", "c"].map((id) => ({ id, status: "done", at: AT })) });
  // A set that proposes the app's edits: a save or delete waits for the user, and the file stays.
  const proposing = (d) => ({
    ...d.tools,
    arti_save: ({ file, baseRevision }) => {
      d.calls.push(["save", file, baseRevision]);
      return { file, proposal: "p-0123456789abcdef" };
    },
    arti_delete: ({ file, baseRevision }) => {
      d.calls.push(["delete", file, baseRevision]);
      return { file, proposal: "p-0123456789abcdef" };
    },
  });
  // The state says so before any call: the first removes nothing either.
  for (const first of ["remove", "save", "state"]) {
    const d = disk({ "arti.json": MANIFEST, "data/board.json": {}, ...Object.fromEntries(listed.map((file) => [file, ask(file.slice(12, -5))])) });
    const state = d.listed("data/board.json", ...listed);
    if (first == "state") state.proposes = true;
    const g = guest({ tools: proposing(d), capabilities: LIVE, state });
    if (first == "save") await g.artidir.save("data/board.json", { a: 1 });
    const base = d.at.get("data/outbox/a.json").revision;
    const box = await g.artidir.outbox();
    box.onReceipts(() => {});
    changed(g, { file: "data/receipts.json", revision: d.put("data/receipts.json", settled()) });
    await wait(10);
    changed(g, { file: "data/outbox", revision: null });
    changed(g, { file: "data/receipts.json", revision: d.put("data/receipts.json", settled()) });
    await wait(10);
    assert.deepEqual(
      d.of("delete"),
      first == "remove" ? [["delete", "data/outbox/a.json", base]] : [],
      `${first}: one proposal at most, then none`,
    );
  }
});

const asked = (id) => ({ version: 1, id, at: AT, kind: "message", text: id });
const outboxOf = (d) => [...d.at.keys()].filter((f) => f.startsWith("data/outbox/")).sort();
const settledAll = (...ids) => ({ version: 1, items: ids.map((id) => ({ id, status: "done", at: AT })) });
const refusedAs = (reason) => (error) => error.reason === reason;

test("answered is read from the receipts' ids whatever their state, and nothing is pruned on misshaped ones", async () => {
  const run = { id: "run-42", digest: "sha256:9f2c", kind: "allow" };
  const id = expectedAnswer(run.id, run.digest);
  const d = disk({ "arti.json": MANIFEST, "data/outbox/kept.json": asked("kept") });
  // Receipts another program left that break their shape: the answer's id is
  // there, its file is not.
  d.put("data/receipts.json", { version: 1, items: [{ id, status: "done" }, { id: "kept", status: "done", at: AT }] }, "schema_mismatch");
  const g = guest({ tools: d.tools, state: d.listed("data/outbox/kept.json") });
  const box = await g.artidir.outbox();
  const heard = [];
  box.onReceipts((items) => heard.push(items));
  assert.equal(await box.answer(run, { allow: true }), false);
  assert.deepEqual(d.of("save"), [], "not made again");
  await until(() => heard.length === 1);
  assert.deepEqual(plain(heard), [[]], "a handler hears no items");
  assert.deepEqual(outboxOf(d), ["data/outbox/kept.json"], "nothing is pruned");
});

test("a page handler that throws does not keep the outbox from hearing a change", async () => {
  const d = disk({ "arti.json": MANIFEST });
  const g = guest({ tools: d.tools, capabilities: LIVE });
  g.artidir.onChange(() => { throw new Error("the page's own"); });
  const box = await g.artidir.outbox();
  const heard = [];
  box.onReceipts((items) => heard.push(items));
  await until(() => heard.length === 1);
  const done = { id: "k3f9", status: "done", at: AT };
  const revision = d.put("data/receipts.json", { version: 1, items: [done] });
  // In a browser the listener's error is reported; here it reaches the test.
  assert.throws(() => changed(g, { file: "data/receipts.json", revision }), /the page's own/);
  await until(() => heard.length === 2);
  assert.deepEqual(plain(heard), [[], [done]]);
});

test("a first read that fails is tried once more, in a host without artidir/live", async () => {
  const wait1 = { id: "q", digest: "1", since: AT, title: "Go on?", kind: "allow" };
  const d = disk({ "arti.json": MANIFEST, "data/waiting.json": { version: 1, items: [wait1] } });
  const failed = new Set();
  const tools = {
    ...d.tools,
    arti_read: (args) => {
      if (args.file !== "arti.json" && !failed.has(args.file)) {
        failed.add(args.file);
        return { isError: true, error: { reason: "busy" } };
      }
      return d.tools.arti_read(args);
    },
  };
  const g = guest({ host: "mcp", tools });
  const box = await g.artidir.outbox();
  const waiting = [];
  box.onWaiting((items) => waiting.push(items));
  await until(() => waiting.length === 1);
  assert.deepEqual(plain(waiting), [[wait1]]);
  assert.ok(failed.has("data/waiting.json") && failed.has("data/receipts.json"));
});

test("a page that only asks still removes what is settled, in a host without artidir/live", async () => {
  const d = disk({ "arti.json": MANIFEST, "data/outbox/old.json": asked("old"), "data/receipts.json": settledAll("old") });
  const g = guest({ host: "mcp", tools: d.tools, state: d.listed("data/outbox/old.json") });
  const box = await g.artidir.outbox();
  await until(() => outboxOf(d).length === 0);
  // Without change events a handler hears its file when it is added, and the
  // receipts are read again before each answer.
  const heard = [];
  box.onReceipts((items) => heard.push(items));
  await until(() => heard.length === 1);
  const id = await box.answer({ id: "q", digest: "1" }, { allow: true });
  d.put("data/receipts.json", settledAll(id));
  assert.equal(await box.answer({ id: "q", digest: "1" }, { allow: false }), false);
  await until(() => heard.length === 2 && outboxOf(d).length === 0);
  assert.deepEqual(plain(heard[1]).map((r) => r.id), [id]);
});

test("pruning takes only receipts the format allows", async () => {
  const names = ["good", "ok", "5", "undefined", "bad"];
  const d = disk({ "arti.json": MANIFEST, ...Object.fromEntries(names.map((id) => [`data/outbox/${id}.json`, asked(id)])) });
  // A receipts file the core judged valid, which this test's host says of anything.
  d.put("data/receipts.json", {
    version: 1,
    items: [null, "undefined", 7, { id: 5, status: "done" }, { id: "../ok", status: "done" }, { id: "Bad", status: "done" },
      { id: "ok", status: "settled" }, { id: "bad", status: "pending" }, { id: "good", status: "expired" }],
  });
  const g = guest({ tools: d.tools, state: d.listed(...names.map((id) => `data/outbox/${id}.json`)) });
  const box = await g.artidir.outbox();
  assert.equal(await box.answer({ id: "q", digest: "1" }, { text: "go" }), expectedAnswer("q", "1"), "answer reads them without failing");
  await until(() => !d.at.has("data/outbox/good.json"));
  await wait(10);
  assert.deepEqual(outboxOf(d), ["data/outbox/5.json", "data/outbox/bad.json", `data/outbox/${expectedAnswer("q", "1")}.json`, "data/outbox/ok.json", "data/outbox/undefined.json"].sort());
});

test("the first receipt of an id is its current one", async () => {
  const d = disk({ "arti.json": MANIFEST, "data/outbox/a.json": asked("a"), "data/outbox/b.json": asked("b") });
  d.put("data/receipts.json", {
    version: 1,
    items: [
      { id: "a", status: "pending", at: AT }, { id: "b", status: "done", at: AT },
      { id: "a", status: "done", at: AT }, { id: "b", status: "pending", at: AT },
    ],
  });
  const g = guest({ tools: d.tools, state: d.listed("data/outbox/a.json", "data/outbox/b.json") });
  await g.artidir.outbox();
  await until(() => !d.at.has("data/outbox/b.json"));
  await wait(10);
  assert.deepEqual(outboxOf(d), ["data/outbox/a.json"]);
});

test("an answer is refused as the core refuses it when the value is not what the item's kind takes", async () => {
  const d = disk({ "arti.json": MANIFEST });
  const g = guest({ tools: d.tools });
  const box = await g.artidir.outbox();
  const item = (kind) => ({ id: kind, digest: "1", kind });
  const refused = [
    [item("see"), { allow: true }],
    [item("allow"), { text: "yes" }],
    [item("choose"), { allow: true }],
    [item("text"), { choice: ["a"] }],
    [item("rate"), { allow: true }],
  ];
  for (const [it, value] of refused) await assert.rejects(box.answer(it, value), refusedAs("invalid_params"), it.kind);
  assert.deepEqual(d.of("save"), [], "nothing written");
  assert.equal(await box.answer(item("allow"), { allow: false }), expectedAnswer("allow", "1"));
  assert.equal(await box.answer(item("choose"), { choice: ["a", "b"] }), expectedAnswer("choose", "1"));
  assert.equal(await box.answer(item("text"), { text: "" }), expectedAnswer("text", "1"));
  assert.equal(await box.answer({ id: "nokind", digest: "1" }, { allow: true }), expectedAnswer("nokind", "1"), "an item with no kind");
});

test("an item whose options say nothing or share an id is given marked without them, takes no answer, and the rest are as they are", async () => {
  const choose = (id, options) => ({ id, digest: "d1", since: AT, title: "Pick " + id, kind: "choose", options, multi: true });
  const good = choose("good", [{ id: "a", text: "A" }, { id: "A", text: " " }]);
  const empty = choose("empty", [{ id: "a", text: "A" }, { id: "b", text: "" }]);
  const twice = choose("twice", [{ id: "a", text: "A" }, { id: "a", text: "B" }]);
  const yes = { id: "yes", digest: "d1", since: AT, title: "Run it", kind: "allow" };
  // The core reads such a file as valid: an item alone is unreadable.
  const d = disk({ "arti.json": MANIFEST, "data/waiting.json": { version: 1, items: [good, empty, twice, yes] } });
  const g = guest({ tools: d.tools });
  const box = await g.artidir.outbox();
  const heard = [];
  box.onWaiting((items) => heard.push(items));
  await wait(5);
  const marked = (item) => ({ id: item.id, digest: item.digest, since: item.since, title: item.title, kind: item.kind, unreadable: true });
  assert.deepEqual(plain(heard), [[good, marked(empty), marked(twice), yes]]);
  for (const item of heard[0].slice(1, 3)) {
    await assert.rejects(box.answer(item, { choice: ["a"] }), refusedAs("invalid_params"), item.id);
  }
  assert.deepEqual(d.of("save"), [], "nothing written");
  assert.equal(await box.answer(heard[0][0], { choice: ["A"] }), expectedAnswer("good", "d1"));
});

test("ask and answer reject, never throw, for what they cannot write", async () => {
  const d = disk({ "arti.json": MANIFEST });
  const g = guest({ tools: d.tools });
  const box = await g.artidir.outbox();
  const calls = [
    () => box.answer(),
    () => box.answer(null, { allow: true }),
    () => box.answer("run-42", { allow: true }),
    () => box.answer({ id: "run-42" }, { allow: true }),
    () => box.answer({ id: 42, digest: "1" }, { allow: true }),
    () => box.answer({ id: "run-42", digest: "1" }),
    () => box.answer({ id: "run-42", digest: "1" }, "yes"),
    () => box.answer({ id: "run-42", digest: "1" }, [true]),
    () => box.ask("message", "text"),
    () => box.ask("message", ["text"]),
    () => box.ask("message", 7),
  ];
  for (const call of calls) {
    let made;
    assert.doesNotThrow(() => { made = call(); }, String(call));
    await assert.rejects(made, refusedAs("invalid_params"), String(call));
  }
  assert.deepEqual(d.of("save"), [], "nothing written");
  assert.ok(await box.ask("run"), "a body may be left out");
  assert.ok(await box.ask("run", null));
});

test("a file found gone is looked for again when a change names it or its folder", async () => {
  const d = disk({ "arti.json": MANIFEST });
  const g = guest({ tools: d.tools, capabilities: LIVE });
  const box = await g.artidir.outbox();
  box.onReceipts(() => {});
  const settle = () => changed(g, { file: "data/receipts.json", revision: d.put("data/receipts.json", settledAll("one", "two", "three")) });
  settle();
  await until(() => d.of("readMany").length === 1);
  await wait(10);
  assert.deepEqual(d.of("readMany"), [["readMany", "data/outbox/one.json", "data/outbox/two.json", "data/outbox/three.json"]]);
  // Another window makes two of them later; the host names one file, and the
  // outbox folder as a whole.
  d.put("data/outbox/one.json", asked("one"));
  d.put("data/outbox/two.json", asked("two"));
  changed(g, { file: "data/outbox/one.json", revision: "sha256:x" });
  settle();
  await until(() => !d.at.has("data/outbox/one.json"));
  await wait(10);
  assert.deepEqual(outboxOf(d), ["data/outbox/two.json"], "a change that named another file leaves the mark");
  // A change to the folder as a whole clears every mark in it.
  changed(g, { dir: "data/outbox" }, "stale");
  settle();
  await until(() => outboxOf(d).length === 0);
  assert.deepEqual(d.of("readMany").slice(1), [
    ["readMany", "data/outbox/one.json"],
    ["readMany", "data/outbox/one.json", "data/outbox/two.json", "data/outbox/three.json"],
  ]);
});

test("twenty changes give one read in flight and one after it", async () => {
  const d = disk({ "arti.json": MANIFEST, "data/waiting.json": { version: 1, items: [] } });
  let hold = null;
  const held = [];
  const tools = {
    ...d.tools,
    arti_read: (args) => {
      const out = () => d.tools.arti_read(args);
      if (!hold) return out();
      return new Promise((resolve) => held.push(() => resolve(out())));
    },
  };
  const g = guest({ tools, capabilities: LIVE });
  const box = await g.artidir.outbox();
  const heard = [];
  box.onReceipts((items) => heard.push(items));
  box.onWaiting(() => {});
  await until(() => heard.length === 1);
  await wait(10);
  const before = d.calls.length;
  hold = true;
  // One read leaves and is held; the nineteen changes after it share one.
  changed(g, { dir: "data" });
  await wait(5);
  for (let n = 0; n < 19; n++) changed(g, { dir: "data" });
  await wait(10);
  hold = false;
  while (held.length) { held.shift()(); await wait(5); }
  await wait(10);
  const reads = d.calls.slice(before).filter((c) => c[0] === "read").map((c) => c[1]).sort();
  assert.deepEqual(reads, ["data/receipts.json", "data/receipts.json", "data/waiting.json", "data/waiting.json"]);
});

test("two answers to one item at once: one writes, the other resolves false", async () => {
  const d = disk({ "arti.json": MANIFEST });
  const g = guest({ tools: d.tools });
  const box = await g.artidir.outbox();
  const item = { id: "run-42", digest: "sha256:9f2c", kind: "allow" };
  const both = await Promise.all([box.answer(item, { allow: true }), box.answer(item, { allow: false })]);
  assert.deepEqual(both.filter(Boolean), [expectedAnswer(item.id, item.digest)]);
  assert.ok(both.includes(false));
  assert.equal(d.of("save").length, 2, "both tried, as creates");
  assert.deepEqual(outboxOf(d), [`data/outbox/${expectedAnswer(item.id, item.digest)}.json`]);
});

test("a create refused for another reason rejects with it, and ask never takes another's file", async () => {
  const d = disk({ "arti.json": MANIFEST });
  let reason = "forbidden";
  const g = guest({ tools: { ...d.tools, arti_save: () => ({ isError: true, error: { reason } }) } });
  const box = await g.artidir.outbox();
  await assert.rejects(box.answer({ id: "q", digest: "1" }, { allow: true }), refusedAs("forbidden"));
  await assert.rejects(box.ask("message", { text: "hi" }), refusedAs("forbidden"));
  // An id that meets a file already there is refused, never written over.
  reason = "exists";
  await assert.rejects(box.ask("message", { text: "hi" }), refusedAs("exists"));
});

test("a delete that meets a conflict is tried again on the next read of the receipts", async () => {
  const d = disk({ "arti.json": MANIFEST, "data/outbox/a.json": asked("a") });
  let conflicts = 1;
  const tools = { ...d.tools, arti_delete: (args) => (conflicts-- > 0 ? { isError: true, error: { reason: "conflict" } } : d.tools.arti_delete(args)) };
  const g = guest({ tools, capabilities: LIVE, state: d.listed("data/outbox/a.json") });
  const box = await g.artidir.outbox();
  let heard = 0;
  box.onReceipts(() => heard++);
  await until(() => heard === 1);
  await wait(10);
  changed(g, { file: "data/receipts.json", revision: d.put("data/receipts.json", settledAll("a")) });
  await until(() => conflicts === 0);
  await wait(10);
  assert.deepEqual(outboxOf(d), ["data/outbox/a.json"]);
  changed(g, { file: "data/receipts.json", revision: d.put("data/receipts.json", settledAll("a")) });
  await until(() => outboxOf(d).length === 0);
  assert.deepEqual(d.of("readMany"), [["readMany", "data/outbox/a.json"]], "its revision read again");
});

test("where only a window answers, an MCP Apps host's refusal of an answer's delete is not sent again", async () => {
  const id = "a-72449e00c33658fb97246f6bf6663dd5";
  const file = `data/outbox/${id}.json`;
  const d = disk({
    "arti.json": { ...MANIFEST, waiting: { file: "waiting.json", answers: "window" } },
    [file]: { version: 1, id, at: AT, kind: "answer", item: "run-42", digest: "sha256:9f2c", allow: true },
    "data/receipts.json": settledAll(id),
  });
  // The view's writes arrive as `mcp`, which may not make, change, or remove an answer there.
  const window = (op) => (args) => {
    if (!/^data\/outbox\/a-/.test(args.file)) return d.tools[`arti_${op}`](args);
    d.calls.push([op, args.file, args.baseRevision]);
    return { isError: true, error: { reason: "forbidden", detail: "window" } };
  };
  const g = guest({ host: "mcp", tools: { ...d.tools, arti_delete: window("delete"), arti_save: window("save") }, state: d.listed(file) });
  const box = await g.artidir.outbox();
  await until(() => d.of("delete").length === 1);
  await assert.rejects(box.answer({ id: "q", digest: "1", kind: "allow" }, { allow: true }), { reason: "forbidden", detail: "window" });
  await box.ask("message");
  await assert.rejects(box.answer({ id: "q", digest: "1", kind: "allow" }, { allow: true }), refusedAs("forbidden"));
  await wait(20);
  assert.deepEqual(d.of("delete"), [["delete", file, d.at.get(file).revision]], "one delete, and the receipts read twice since");
  assert.deepEqual(d.of("readMany"), [], "nor is its revision read again");
});

test("a second injection leaves the first client in place", () => {
  const g = guest();
  const first = g.artidir;
  const context = vm.createContext({ window: g.window, document: g.window.document, console, setTimeout, Promise, Date, JSON });
  vm.runInContext(`(${script.trim()})({host:"desktop",bridge:2,limits:{}});`, context);
  assert.equal(g.window.artidir, first);
});

test("the module uses the injected client", async () => {
  const g = guest();
  const { module } = await build();
  const context = vm.createContext({ window: g.window, document: g.window.document, console, setTimeout, Promise, Date, JSON });
  const mod = new vm.SourceTextModule(module, { context });
  await mod.link(() => {});
  await mod.evaluate();
  assert.equal(mod.namespace.default, g.artidir);
  assert.deepEqual(await mod.namespace.connect(), STATE);
});

test("the module exports each method of the client by its name, and nothing else", async () => {
  const g = guest();
  const { module } = await build();
  const context = vm.createContext({ window: g.window, document: g.window.document, console, setTimeout, Promise, Date, JSON });
  const mod = new vm.SourceTextModule(module, { context });
  await mod.link(() => {});
  await mod.evaluate();
  const exported = Object.keys(mod.namespace).filter((name) => name !== "default");
  // A getter, such as `state`, is read from the default export, not exported.
  const methods = Object.entries(Object.getOwnPropertyDescriptors(g.artidir))
    .filter(([, member]) => typeof member.value === "function")
    .map(([name]) => name);
  assert.deepEqual(
    { notExported: methods.filter((name) => !exported.includes(name)), notAMethod: exported.filter((name) => !methods.includes(name)) },
    { notExported: [], notAMethod: [] },
  );
});

test("dist/ is current; the injected script is one expression within 10.5 KB", async () => {
  const { script: built, module } = await build();
  assert.equal(script, built, "run `npm run build` and commit dist/");
  const committed = readFileSync(new URL("../dist/artidir-client.mjs", import.meta.url), "utf8");
  assert.equal(committed, module, "run `npm run build` and commit dist/");
  assert.ok(Buffer.byteLength(script) <= 10752, `${Buffer.byteLength(script)} bytes`);
  assert.ok(script.startsWith("(function(") && script.trim().endsWith("})"));
  assert.ok(!script.includes("</script"), "it can be placed inside a script element");
});

test("tokens.css defines exactly the 76 MCP Apps style variables", () => {
  const css = readFileSync(new URL("../tokens.css", import.meta.url), "utf8");
  const names = [...css.matchAll(/^\s+(--[a-z0-9-]+):/gm)].map((m) => m[1]);
  assert.equal(names.length, 76);
  assert.equal(new Set(names).size, 76);
  const style = readFileSync(new URL("../style.css", import.meta.url), "utf8");
  for (const used of style.matchAll(/var\((--[a-z0-9-]+)\)/g)) {
    assert.ok(names.includes(used[1]), `style.css uses only tokens: ${used[1]}`);
  }
});
