// A workspace in the page's memory, and the host an open app talks to. The
// Mac window and the phone that a page draws read one of these, so what is
// written from either shows in both. An app in it is the one artidir ships,
// in a frame with no origin, on the client every guest gets (spec/bridge.md).
// Nothing is sent anywhere, and all of it is gone when the page closes.
"use strict";

const pretty = value => JSON.stringify(value, null, 2) + "\n";
const parsed = text => { try { return JSON.parse(text); } catch { return undefined; } };
const bytesOf = held => held.base64 === undefined ? new TextEncoder().encode(held) : Uint8Array.from(atob(held.base64), one => one.charCodeAt(0));
const OPENED = Date.now(), DAY = 1440;
// `data/**/*.json` as a rule over a whole path.
const matcher = glob => new RegExp("^" + glob.split("**").map(part => part.split("*").map(word => word.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join("[^/]*")).join(".*") + "$");
// A day and an hour, as the Mac writes them.
const stamp = iso => new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "short", year: "numeric", hour: "numeric", minute: "2-digit", hour12: true }).format(new Date(iso)).replace(",", " at");
// How long ago, as the apps say it; `n` is in minutes.
function ago(n) {
  if (n < 1) return "just now";
  if (n < 60) return `${Math.floor(n)} minute${n < 2 ? "" : "s"} ago`;
  if (n < DAY) return `${Math.floor(n / 60)} hour${n < 120 ? "" : "s"} ago`;
  return n < 2 * DAY ? "yesterday" : `${Math.floor(n / DAY)} days ago`;
}
const span = n => ago(n).replace(" ago", "").replace("yesterday", "1 day");

class Space {
  constructor(data) {
    this.data = data;
    // By name, in the language of the page.
    this.apps = [...data.apps].sort((a, b) => a.name.toLowerCase() < b.name.toLowerCase() ? -1 : 1);
    this.bundles = {};
    this.loads = {};
    this.guests = new Set();
    this.seen = new Set();
    this.fill();
  }

  // As the page opened it.
  fill() {
    this.min = 0;
    this.files = new Map();
    this.log = [];
    this.fresh = new Set(["morning-paper"]);
    this.reach = true;
    this.every = true;
    this.given = true; // the folder an app asked for
    this.may = new Set();
    this.agents = this.data.agents.map(a => ({ ...a }));
    for (const [path, text] of Object.entries(this.data.files)) this.files.set(path, this.held(text, -180, "disk"));
    for (const { path, was, now, at, who } of this.data.history.map(e => ({ ...e, was: listOf(e.was), now: listOf(e.now) }))) {
      this.files.set(path, this.held(now, at, who));
      this.log.unshift({ op: "write", path, who, at, was: this.held(was, at - 1, who), now: this.files.get(path) });
    }
    this.files.set("apps/morning-paper/data/waiting.json", this.held(pretty({ version: 1, items: [this.question(0)] }), -22, "disk"));
    for (const id of Object.keys(this.bundles)) this.seed(id);
  }
  reset() { this.fill(); this.guests.forEach(g => g.open()); this.tell(); }

  held(text, at, by) { return { text, at, by, revision: revision(bytesOf(text)) }; }
  time(min = this.min) { return new Date(OPENED + min * 60000).toISOString(); }
  on(f) { this.seen.add(f); return () => this.seen.delete(f); }
  tell() { this.seen.forEach(f => f()); }
  app(id) { return this.apps.find(a => a.id === id); }

  // Fetched once, however many screens ask for it.
  load(id) { return this.loads[id] ||= this.fetched(id).catch(error => { delete this.loads[id]; throw error; }); }
  async fetched(id) {
    if (this.bundles[id]) return this.bundles[id];
    const answer = await fetch(`apps/${(this.data.served || {})[id] || id}.json`);
    if (!answer.ok) throw answer;
    this.bundles[id] = await answer.json();
    // Its reader sees the notes this workspace holds.
    if (this.bundles[id].folders.obsidian) this.bundles[id].folders.obsidian.files = this.data.notes;
    this.seed(id);
    this.tell();
    return this.bundles[id];
  }
  seed(id) {
    const agent = this.agents.find(a => a.app === id), { html, files } = this.bundles[id];
    // Its page, without what the core puts ahead of it for the frame.
    for (const [file, text] of [["app.html", html.replace(/<meta http-equiv="Content-Security-Policy"[\s\S]*?<\/script>/, "")], ...Object.entries(files)]) {
      const path = `apps/${id}/${file}`;
      if (!this.files.has(path)) this.files.set(path, this.held(text, agent && file.startsWith(agent.fills) ? agent.at : -6 * DAY, "disk"));
    }
  }
  of(id) { const from = `apps/${id}/`; return new Map([...this.files].filter(([p]) => p.startsWith(from)).map(([p, h]) => [p.slice(from.length), h])); }

  // A write through the core: history keeps what it replaced.
  put(path, text, who, but) {
    const was = this.files.get(path), now = this.held(text, this.min, who);
    this.files.set(path, now);
    this.log.unshift({ op: who.op || (was ? "write" : "create"), path, who, at: this.min, was, now });
    this.told(path, now, but);
    return now;
  }
  remove(path, who, but) {
    const was = this.files.get(path);
    this.files.delete(path);
    this.log.unshift({ op: "delete", path, who, at: this.min, was });
    this.told(path, null, but);
  }
  // An editor's save: straight to the disk, so nothing checks or records it.
  edit(path, text) { const now = this.held(text, this.min, "disk"); this.files.set(path, now); this.told(path, now); }
  told(path, now, but) {
    this.guests.forEach(g => { if (g !== but && !g.past && path.startsWith(g.root)) g.tell("notifications/artidir/changed", { file: path.slice(g.root.length), revision: now && now.revision }); });
    this.tell();
  }
  // The workspace's app as it stood after a change.
  past(entry) {
    const id = entry.path.split("/")[1], files = this.of(id), from = `apps/${id}/`;
    for (const later of this.log.slice(0, this.log.indexOf(entry))) {
      if (!later.path.startsWith(from)) continue;
      if (later.was) files.set(later.path.slice(from.length), later.was); else files.delete(later.path.slice(from.length));
    }
    return files;
  }

  // The files of a folder that no app holds: the workspace's notes or its artifacts, or a folder beside it.
  folder(name) {
    const { notes, papers, folders, artifacts } = this.data;
    return Object.entries(name === "artifacts" ? artifacts : folders[name] || { ...notes, ...papers }).map(([name, held]) => {
      const text = typeof held === "string" ? held : "", n = bytesOf(text).length, { size = n < 1000 ? `${n} bytes` : `${Math.round(n / 1000)} KB`, draw } = held && held.size ? held : papers[name] || {};
      return { name, text, size, draw, kind: KINDS[extOf(name)] || "File", label: name.replace(/\.\w+$/, "") };
    });
  }

  // What the app's own tile file says: a line, and a count.
  tile(id) {
    const held = this.files.get(`apps/${id}/${this.app(id).tile || "-"}`), value = held && parsed(held.text);
    return value ? { line: value.line || "", count: value.count || 0 } : { line: "", count: 0 };
  }

  state(agent) { return this.min - agent.at > agent.every ? "late" : "on"; }
  out(id) { const a = this.agents.find(a => a.app === id); return !!a && this.state(a) === "late"; }

  question(n) {
    const asked = this.data.questions[n];
    return { id: asked.id, digest: "sha256:" + sha256(asked.title), since: this.time(this.min - (n ? 0 : 22)), title: asked.title, kind: asked.kind, ...(asked.options ? { options: asked.options } : {}) };
  }
  waiting() {
    const root = "apps/morning-paper/data/", receipts = parsed((this.files.get(root + "receipts.json") || { text: "{}" }).text).items || [];
    return parsed(this.files.get(root + "waiting.json").text).items.map(item => {
      const id = "a-" + sha256(item.id + "\0" + item.digest).slice(0, 32), path = `${root}outbox/${id}.json`, done = receipts.some(r => r.id === id), held = this.files.get(path) || (done && this.log.find(e => e.path === path && e.now) || {}).now;
      return { ...item, app: "morning-paper", ref: id, asked: this.min - (Date.parse(item.since) - OPENED) / 60000, answer: held && parsed(held.text), by: held && held.by, done };
    });
  }
  unanswered() { return this.waiting().filter(w => !w.answer).length; }
  answer(item, value, who) {
    this.put(`apps/morning-paper/data/outbox/${item.ref}.json`, pretty({ version: 1, id: item.ref, at: this.time(), kind: "answer", item: item.id, digest: item.digest, ...value }), who);
  }

  /* what happens outside the window, by a reader's press */
  // The morning's agent runs: it takes the answers, then writes its issue.
  issue() {
    const root = "apps/morning-paper/", agent = this.agents.find(a => a.app === "morning-paper"), who = { principal: "cli", by: "morning-editor" };
    const taken = this.waiting().filter(w => w.answer);
    agent.at = this.min;
    agent.ran = this.min;
    this.fresh.add("morning-paper");
    if (taken.length) {
      const held = parsed((this.files.get(root + "data/receipts.json") || { text: '{"version":1,"items":[]}' }).text);
      this.put(root + "data/receipts.json", pretty({ ...held, items: [...taken.map(w => ({ id: w.ref, status: "done", at: this.time(), by: "Morning Editor" })), ...held.items] }), who);
    }
    for (const { file, text } of this.data.issue) this.put(root + file, text, who);
  }
  issued() { return this.files.has("apps/morning-paper/" + this.data.issue[0].file); }
  // An agent adds a question to the file its app names.
  ask() {
    const path = "apps/morning-paper/data/waiting.json", held = parsed(this.files.get(path).text);
    if (held.items.length < this.data.questions.length) this.put(path, pretty({ version: 1, items: [this.question(held.items.length), ...held.items] }), { principal: "cli", by: "morning-editor" });
  }
  to(min) { this.min = min; this.tell(); }
  day() { this.to(this.min + DAY); }
}

// One app at work: its page in a frame of no origin, and what answers it.
// `who` writes: the window's own app, or one a device opened. `may` says
// whether it writes now, and `past` holds the files of an earlier moment.
class Guest {
  constructor(space, id, { who = { principal: "guest" }, may = () => true, past = null, room = 760, theme = "dark" } = {}) {
    Object.assign(this, { space, id, who, may, past, room, theme, root: `apps/${id}/` });
    this.view = make("div", { class: "guest" + (theme === "light" ? " light" : "") });
    new ResizeObserver(() => this.fit()).observe(this.view);
    this.open();
  }
  get files() { return this.past || this.space.of(this.id); }

  async open() {
    if (this.frame) this.frame.remove();
    this.space.guests.add(this);
    let bundle;
    try { bundle = await this.space.load(this.id); } catch {
      this.view.replaceChildren(make("p", { class: "guest-no" }, "لم يصل التطبيق. حدّث الصفحة."));
      return;
    }
    const name = this.space.app(this.id).name;
    this.frame = make("iframe", { sandbox: "allow-scripts", title: name });
    this.frame.srcdoc = bundle.html;
    this.view.replaceChildren(this.frame);
    this.fit();
  }
  close() { this.space.guests.delete(this); this.view.remove(); }

  // The room a Mac's pane would give it, drawn smaller where the page has less.
  fit() {
    const wide = this.view.clientWidth;
    if (!this.frame || !wide) return;
    const scale = wide < Math.min(480, this.room * .65) || this.who.by ? 1 : Math.min(1, wide / this.room);
    Object.assign(this.frame.style, { width: wide / scale + "px", height: this.view.clientHeight / scale + "px", transform: scale === 1 ? "" : `scale(${scale})` });
  }

  post(message) { if (this.frame && this.frame.contentWindow) this.frame.contentWindow.postMessage({ jsonrpc: "2.0", ...message }, "*"); }
  tell(method, params) { this.post({ method, params }); }
  folders() { return Object.entries(this.space.bundles[this.id].folders); }

  hear({ id, method, params }) {
    if (method === "ui/initialize") {
      this.post({ id, result: {
        protocolVersion: "2026-01-26", hostInfo: { name: "artidir.com", version: "1" },
        hostCapabilities: { experimental: { "artidir/live": {}, "artidir/dirty": {}, "artidir/folders": {} } },
        hostContext: { theme: this.theme, artidir: { bridge: 2 } } } });
    } else if (method === "ui/notifications/initialized") {
      const writable = !this.past && this.may();
      this.tell("ui/notifications/tool-result", { structuredContent: {
        app: "main:apps/" + this.id, writable, truncated: false,
        files: [...this.files].filter(([file]) => file.startsWith("data/")).map(([file, held]) => ({ file, revision: held.revision, state: "valid", writable })),
        folders: this.folders().map(([name]) => ({ name, granted: this.space.given })) } });
    } else if (method === "tools/call") {
      let result;
      try { result = { structuredContent: this.tool(params.name, params.arguments || {}) }; } catch (error) { result = { isError: true, structuredContent: error && error.reason ? error : { reason: "internal" } }; }
      this.post({ id, result });
    } else if (id != null) this.post({ id, error: { code: -32601, message: "method not found", data: { reason: "unsupported" } } });
  }

  tool(name, args) {
    if (this.who.by && !this.space.reach) throw { reason: "unavailable" };
    const folder = args.folder == null ? null : (this.folders().find(([n]) => n === args.folder) || [])[1];
    if (args.folder != null && !(folder && this.space.given)) throw { reason: "forbidden", detail: "not_granted" };
    const files = folder ? new Map(Object.entries(folder.files).map(([f, text]) => [f, { text, at: folder.at && folder.at[f] !== undefined ? folder.at[f] : -6 * DAY, revision: revision(bytesOf(text)) }])) : this.files;
    const about = (file, held) => ({ file, revision: held.revision, size: bytesOf(held.text).length, modified: this.space.time(held.at) });
    const entry = (file, held) => {
      if (held.text.base64 !== undefined) return { ...about(file, held), encoding: "base64", state: "valid", content: held.text.base64 };
      const json = /\.json$/.test(file), content = json ? parsed(held.text) : held.text;
      return { ...about(file, held), encoding: json && content !== undefined ? "json" : "utf8", state: content === undefined ? "invalid_json" : "valid", content: content === undefined ? held.text : content };
    };
    const need = file => { if (!files.has(file)) throw { reason: "not_found" }; return files.get(file); };
    const all = [...files.keys()].sort();
    if (name === "arti_read") return entry(args.file, need(args.file));
    if (name === "arti_read_many") return { files: (args.files || all.filter(f => matcher(args.glob || "**").test(f))).map(f => files.has(f) ? entry(f, files.get(f)) : { file: f, error: "not_found" }), truncated: false };
    if (name === "arti_list") {
      const row = f => ({ ...about(f, files.get(f)), kind: "file" });
      if (!folder) return { entries: all.filter(f => matcher(args.glob || "**").test(f)).map(row), truncated: false };
      const inside = args.dir ? args.dir.replace(/\/$/, "") + "/" : "", names = new Set(all.filter(f => f.startsWith(inside)).map(f => f.slice(inside.length).split("/")[0]));
      return { folder: args.folder, truncated: false, entries: [...names].map(n => files.has(inside + n) ? row(inside + n) : { file: inside + n, kind: "folder", modified: this.space.time(-6 * DAY) }) };
    }
    if (name === "arti_save" || name === "arti_delete") {
      // An app writes in its own data/ and nowhere else, on the revision it read.
      if (folder || this.past || !this.may() || !/^data\/[^/]/.test(args.file)) throw { reason: "forbidden" };
      const held = files.get(args.file);
      if ((held ? held.revision : null) !== (args.baseRevision || null)) throw { reason: "conflict", current: held ? { revision: held.revision, content: entry(args.file, held).content } : null };
      if (name === "arti_save") return { file: args.file, revision: this.space.put(this.root + args.file, args.text !== undefined ? args.text : pretty(args.data), this.who, this).revision, state: "valid" };
      need(args.file);
      this.space.remove(this.root + args.file, this.who, this);
      return { file: args.file };
    }
    if (name === "arti_log") return {};
    throw { reason: "unsupported" };
  }
}
addEventListener("message", event => {
  if (!SPACE || !event.data || event.data.jsonrpc !== "2.0") return;
  for (const guest of SPACE.guests) if (guest.frame && event.source === guest.frame.contentWindow) guest.hear(event.data);
});

/* ---------- what both screens draw ---------- */
// Symbols in the line of the system's own, 24 units.
const SYMBOLS = {
  side: '<rect x="3" y="5" width="18" height="14" rx="3"/><path d="M9 5v14M5.3 8.3h1.4M5.3 11h1.4"/>', insp: '<rect x="3" y="5" width="18" height="14" rx="3"/><path d="M15 5v14M17.3 8.3h1.4M17.3 11h1.4"/>',
  search: '<circle cx="10.5" cy="10.5" r="6"/><path d="m15 15 5 5"/>', recents: '<path d="M4.6 9A8 8 0 1 1 4 12.5M4.5 5v4.2h4.2M12 7.8V12l3 2"/>',
  back: '<path d="m14.5 5-7 7 7 7"/>', next: '<path d="m9.5 5 7 7-7 7"/>', down: '<path d="m6 9.5 6 6 6-6"/>', photo: '<rect x="3" y="5" width="18" height="14" rx="3"/><path d="m4 16.5 4.8-4.6 4 3.7 2.4-2.1 4.8 4"/><circle cx="15.4" cy="9.3" r="1.2"/>',
  dir: '<path d="M3 8a2.5 2.5 0 0 1 2.5-2.5h3.3l2 2.2h7.7A2.5 2.5 0 0 1 21 10.2v6.3A2.5 2.5 0 0 1 18.5 19h-13A2.5 2.5 0 0 1 3 16.5Z"/>', arts: '<path d="M5.65 9.7h12.7A2.65 2.65 0 0 1 21 12.35v5.3a2.65 2.65 0 0 1-2.65 2.65H5.65A2.65 2.65 0 0 1 3 17.65v-5.3A2.65 2.65 0 0 1 5.65 9.7ZM4.8 9.7V8.8a2.1 2.1 0 0 1 2.1-2.1h10.2a2.1 2.1 0 0 1 2.1 2.1v.9M7.14 6.7V5.8a2.1 2.1 0 0 1 2.1-2.1h5.52a2.1 2.1 0 0 1 2.1 2.1v.9"/><path d="M8.18 15Q12 15 12 11.18 12 15 15.82 15 12 15 12 18.82 12 15 8.18 15Z" fill="currentColor" stroke="none"/>', pin: '<path d="M9 4h6l-.7 6 2.7 3H7l2.7-3ZM12 13v7" fill="currentColor"/>', plus: '<path d="M12 5v14M5 12h14"/>',
  copy: '<rect x="8" y="8" width="12" height="12" rx="2.5"/><path d="M16 8V6.5A2.5 2.5 0 0 0 13.5 4h-7A2.5 2.5 0 0 0 4 6.5v7A2.5 2.5 0 0 0 6.5 16H8"/>', gear: '<circle cx="12" cy="12" r="3"/><path d="M12 3.5v2.3M12 18.2v2.3M20.5 12h-2.3M5.8 12H3.5M18 6l-1.6 1.6M7.6 16.4 6 18M18 18l-1.6-1.6M7.6 7.6 6 6"/><circle cx="12" cy="12" r="6.2"/>',
  laptop: '<path d="M5 6.5A1.5 1.5 0 0 1 6.5 5h11A1.5 1.5 0 0 1 19 6.5V16H5Z"/><path d="M2.5 18.5h19"/>', display: '<rect x="3" y="4.5" width="18" height="12" rx="2" fill="currentColor"/><path d="M9.5 20h5M12 16.5V20"/>',
  tray: '<path d="M3.5 13.5 6 6.8A2 2 0 0 1 7.9 5.5h8.2A2 2 0 0 1 18 6.8l2.5 6.7V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2Z"/><path d="M3.5 13.5h5a3.5 3.5 0 0 0 7 0h5M8 8.5h8M7.2 11h9.6"/>',
  more: '<circle cx="6" cy="12" r="1.2" fill="currentColor"/><circle cx="12" cy="12" r="1.2" fill="currentColor"/><circle cx="18" cy="12" r="1.2" fill="currentColor"/>', moreo: '<circle cx="12" cy="12" r="8.5"/><circle cx="8" cy="12" r=".7" fill="currentColor"/><circle cx="12" cy="12" r=".7" fill="currentColor"/><circle cx="16" cy="12" r=".7" fill="currentColor"/>', info: '<circle cx="12" cy="12" r="8.5"/><path d="M11 11h1.3v5M12 7.8v.3M10.5 16h3.5"/>',
  x: '<path d="m6 6 12 12M18 6 6 18"/>', check: '<circle cx="12" cy="12" r="8.5"/><path d="m8.3 12.3 2.5 2.5 5-5.3"/>', clock: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>', reload: '<path d="M19.5 12a7.5 7.5 0 1 1-2.3-5.4M19.5 3.5V7.5h-4"/>', tick: '<path d="m5 12.5 4.5 4.5L19 7"/>',
  grid: '<g fill="currentColor"><rect x="4" y="4" width="7" height="7" rx="1.8"/><rect x="13" y="4" width="7" height="7" rx="1.8"/><rect x="4" y="13" width="7" height="7" rx="1.8"/><rect x="13" y="13" width="7" height="7" rx="1.8"/></g>', people: '<g fill="currentColor"><circle cx="8" cy="8.3" r="3"/><circle cx="16" cy="7.3" r="3.3"/><path d="M2 18c0-3 2.7-5 6-5 1 0 1.9.2 2.7.5A7 7 0 0 0 8.8 18ZM10.3 18c0-3.3 2.5-5.5 5.7-5.5s6 2.2 6 5.5Z"/></g>',
  dirf: '<path d="M3 8a2.5 2.5 0 0 1 2.5-2.5h3.3l2 2h7.7A2.5 2.5 0 0 1 21 10H3ZM3 11.5h18v5a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 16.5Z" fill="currentColor" stroke="none"/>',
};
const sym = name => make("span", { class: "sy", "aria-hidden": "true", html: `<svg viewBox="0 0 24 24">${SYMBOLS[name]}</svg>` });
// An app's or an agent's icon.
function face(name, accent, size, out) {
  return make("span", { class: "ic" + (out ? " out" : ""), style: `--s:${size}px;--c:${accent}`, "aria-hidden": "true", html: WORKSPACE.icons[name] });
}
const appFace = (space, id, size) => face(id, space.app(id).accent, size, space.out(id));
const press2 = (cls, props, ...kids) => make("button", { type: "button", class: cls, ...props }, ...kids);
// A file's kind, in the apps' words, and its icon: a page with a mark and a color for its format, or a small
// picture of what it holds where the apps make one.
const extOf = name => name.split(".").pop().toLowerCase();
const KINDS = { md: "Markdown", html: "Page", json: "JSON", txt: "Text", csv: "Text", py: "Text", css: "Text", pdf: "PDF", png: "Image", jpg: "Image", svg: "Image" };
const lined = d => `<svg viewBox="0 0 24 24">${d}</svg>`, CODE = ["#7a55ba", lined('<path d="m8 7-5 5 5 5M16 7l5 5-5 5"/>')], PICTURE = ["#a5478f", lined(SYMBOLS.photo)];
const SHEETS = { md: ["#3a6fc4", "#"], json: ["#a06d14", "{}"], html: ["#1c847d", lined('<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c5 5 5 12 0 17M12 3.5c-5 5-5 12 0 17"/>')], csv: ["#2a7f50", lined('<rect x="3.5" y="5" width="17" height="14" rx="2"/><path d="M3.5 10h17M3.5 14.5h17M10 5v14"/>')], txt: ["#5c6878", lined('<path d="M4 7h16M4 12h16M4 17h10"/>')], pdf: ["#b8453d", lined('<path d="M4 5h16M4 9h16M5 19l5-5 3 3 2-2 4 4"/>')], py: CODE, css: CODE, png: PICTURE, jpg: PICTURE, svg: PICTURE };
const DOC = name => { const ext = extOf(name), [color, mark] = SHEETS[ext] || ["#5c6878", ""]; return make("span", { class: "docf", style: `color:${color}`, "aria-hidden": "true" }, make("b", { html: mark }), make("i", {}, ext.toUpperCase())); };
const pictured = file => `data:image/svg+xml,${encodeURIComponent(file.draw)}`;
const fileFace = file => file.draw ? make("img", { class: "thumb", src: pictured(file), alt: "" }) : DOC(file.name);
const HEADLINE = { create: "Created", write: "Changed", delete: "Deleted", restore: "Restored" };
const headline = ({ op, who }) => HEADLINE[op] + ({ guest: " by the app" + (who.by ? ` on “${who.by}”` : ""), device: ` from “${who.by}”`, cli: ` by the command line as “${who.by}”`, shell: " by you" })[who.principal];
const answered = w => ({ shell: "Answered in artidir on this Mac", device: "Answered from a device you added", guest: "Answered in its app" })[w.by.principal] + " · " + (w.done ? "done" : "not taken yet");
// The workspace every screen of the page shows, made when a page has one.
let SPACE = null;
const space = () => SPACE || (SPACE = new Space(WORKSPACE));
