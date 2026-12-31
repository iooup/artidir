// The Mac app's window, drawn from the page's workspace (space.js): its
// sidebar, Home over a dotted ground, the apps themselves at work, Agents,
// Waiting, history in the inspector, and the palette. It follows the app's
// own measures and words; what the app draws and this does not is plain
// drawing and takes no press.
"use strict";

// What the window says of the machine it is on, and of its keys.
const ON_MAC = { name: "نافذة artidir لـ Mac، تعمل", here: "This Mac", inline: "this Mac", reveal: "Reveal in Finder", keys: ["⌘K", "⌘1–9", "⌘,"] };

// The workspace, by its folder's name, as the window names every folder.
const SPACE_NAME = "ArtidirSpace";

class MacWindow {
  // `only` draws one page of the pane by itself; `side` and `insp` hold the
  // sidebar and the inspector open or shut whatever the room; `find` opens
  // the palette on some words; `folders` adds the folders beside the workspace;
  // `full` draws each app at its own size, whatever the room, and `room` as if
  // the pane were that wide; `words` are another machine's.
  constructor(el, { open = null, tools = false, only = null, side = null, insp = null, find = null, folders = false, full = false, room = null, words = ON_MAC } = {}) {
    this.el = el;
    this.space = space();
    this.open = [];
    this.guests = {};
    this.as = full ? { room: 0 } : room ? { room } : {};
    Object.assign(this, { only, words, side0: side, insp0: insp, beside: folders ? Object.keys(this.space.data.folders) : [] });
    this.trail = [only || "home"];
    this.at = 0;
    this.ground = "tide";
    this.agent = null;
    this.filter = "";
    this.build();
    if (tools) this.events();
    new ResizeObserver(() => this.sized()).observe(this.win);
    // The ground follows the pane once it has stopped moving.
    let still;
    new ResizeObserver(() => { clearTimeout(still); still = setTimeout(() => { if (!this.canvas.hidden) this.drawGround(); }, 80); }).observe(this.canvas.parentElement);
    this.space.on(() => this.draw());
    this.sized();
    if (open) this.go("app:" + open);
    if (find) this.palette(find, { quiet: true });
  }
  get view() { return this.trail[this.at]; }
  get app() { return this.view.startsWith("app:") ? this.view.slice(4) : null; }

  build() {
    const button = (name, label, act, cls = "") => press2("mb-i " + cls, { "aria-label": label, title: label, onclick: act }, sym(name));
    this.side = make("aside", { class: "mw-side" });
    this.head = make("header", { class: "mw-head" });
    this.apps = make("div", { class: "mw-apps" });
    this.page = make("div", { class: "mw-page" });
    this.canvas = make("canvas", { class: "mw-ground", "aria-hidden": "true" });
    this.insp = make("aside", { class: "mw-insp", "aria-label": "Inspector" });
    this.over = make("div", { class: "mw-over" });
    this.top = make("div", { class: "mw-top" }, make("span", { class: "lights", "aria-hidden": "true" }, make("i"), make("i"), make("i")),
      button("side", "Hide or show the sidebar", () => this.toggle("side")), press2("mb-i", { "aria-label": "Home", title: "Home", onclick: () => this.go("home") }, make("img", { src: "assets/snail.svg", alt: "", width: "20", height: "20" })),
      button("search", "Search", () => this.palette(), "end"), sym("recents"));
    this.win = make("div", { class: "mw", role: "group", dir: "ltr", lang: "en", "aria-label": this.words.name }, this.side,
      make("section", { class: "mw-pane" }, this.canvas, this.head, make("div", { class: "mw-body" }, this.page, this.apps)), this.insp, this.top, this.over);
    if (this.only) this.win.classList.add("only");
    this.win.addEventListener("keydown", e => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") { e.preventDefault(); this.palette(); }
      if (e.key === "Escape") this.shut();
    });
    this.over.addEventListener("click", e => { if (e.target === this.over) this.shut(); });
    this.el.append(this.win);
  }

  // What the window has room for: the sidebar, and the inspector beside the pane.
  sized() {
    const wide = this.win.clientWidth, room = wide >= 1000 ? "wide" : wide >= 620 ? "mid" : "slim";
    if (room !== this.room) { this.room = room; this.sideOn = this.side0 ?? room !== "slim"; this.inspOn = this.insp0 ?? room === "wide"; }
    if (wide) this.draw();
  }
  toggle(what) { this.show(what, !this[what + "On"]); }
  // A window with room for one of the two gives it to the last one asked for.
  show(what, on) {
    this[what + "On"] = on;
    if (this.room === "mid" && what === "insp") this.sideOn = !on && this.side0 !== false;
    if (this.room === "mid" && what === "side" && on) this.inspOn = false;
    this.draw();
  }
  shut() { this.over.replaceChildren(); this.over.className = "mw-over"; if (this.back) { this.back.focus({ preventScroll: true }); this.back = null; } }

  go(view, keep) {
    this.shut();
    if (!keep && view !== this.view) { this.trail = [...this.trail.slice(0, this.at + 1), view]; this.at = this.trail.length - 1; }
    if (this.room === "slim") this.sideOn = false;
    if (this.app) {
      this.space.fresh.delete(this.app);
      if (!this.open.includes(this.app)) this.open.push(this.app);
      if (!this.guests[this.app]) { this.guests[this.app] = new Guest(this.space, this.app, this.as); this.apps.append(this.guests[this.app].view); }
    }
    this.leavePast();
    this.space.tell();
    this.page.scrollTop = 0;
  }
  step(by) { const to = this.at + by; if (this.trail[to]) { this.at = to; this.go(this.trail[to], true); } }
  shutApp(id) {
    this.open = this.open.filter(a => a !== id);
    this.guests[id].close();
    delete this.guests[id];
    this.trail = this.trail.map(v => v === "app:" + id ? "home" : v);
    this.draw();
  }
  showPast(entry) {
    this.leavePast();
    this.past = { entry, guest: new Guest(this.space, this.app, { ...this.as, past: this.space.past(entry) }) };
    this.past.guest.view.classList.add("was");
    this.past.bar = make("div", { class: "mw-past" }, sym("recents"), make("span", {}, make("bdi", {}, this.space.app(this.app).name), ` as it was on ${stamp(this.space.time(entry.at))}. This is the past: it is read-only, and nothing here is saved.`), press2("mb", { onclick: () => { this.leavePast(); this.draw(); } }, "Back to Now"));
    this.apps.append(this.past.bar, this.past.guest.view);
    this.draw();
  }
  leavePast() { if (this.past) { this.past.guest.close(); this.past.bar.remove(); } this.past = null; }

  /* ---- drawing */
  draw() {
    const s = this.space, app = this.app;
    this.win.dataset.room = this.room;
    this.win.dataset.asleep = !s.reach;
    this.win.dataset.side = !!this.sideOn;
    const insp = this.inspOn && (app || this.view === "agents" && this.agent);
    this.win.dataset.insp = !!insp;
    this.win.dataset.view = app ? "app" : this.view.split(":")[0];
    this.drawSide();
    this.drawHead();
    for (const [id, guest] of Object.entries(this.guests)) guest.view.hidden = id !== app || !!this.past;
    this.apps.hidden = !app;
    this.page.hidden = !!app;
    if (!app) {
      const [kind, rest] = [this.view.split(":")[0], this.view.slice(this.view.indexOf(":") + 1)], top = this.page.scrollTop, held = this.page.contains(document.activeElement) && document.activeElement.dataset.key;
      this.page.className = "mw-page is-" + kind;
      this.page.replaceChildren(...{ home: () => this.home(), agents: () => this.agentsPage(), waiting: () => this.waitingPage(), folder: () => this.folder(rest) }[kind]());
      this.page.scrollTop = top;
      if (held) { const again = $(`[data-key="${held}"]`, this.page); if (again) { again.focus({ preventScroll: true }); if (again.setSelectionRange) again.setSelectionRange(99, 99); } }
    }
    const desk = !app && ["home", "waiting"].includes(this.view);
    this.canvas.hidden = !desk;
    if (desk) this.drawGround();
    this.insp.replaceChildren(...(insp ? app ? this.appInspector() : this.agentInspector() : []));
  }
  drawGround() {
    const wide = this.canvas.parentElement.clientWidth, tall = this.canvas.parentElement.clientHeight, key = [this.ground, wide, tall].join();
    if (!wide || key === this.drawn) return;
    this.drawn = key;
    GROUNDS.draw(this.canvas, this.ground, wide, tall, 34);
  }

  tileOf(id, size, big) {
    const s = this.space, app = s.app(id), { line, count } = s.tile(id), on = this.open.includes(id);
    return make("div", { class: "tile" + (on ? " on" : "") + (this.newOnly && big && !s.fresh.has(id) ? " dim" : "") },
      press2("tile-b", { "aria-label": app.name, "aria-current": this.app === id, "data-key": (big ? "h-" : "s-") + id, onclick: () => this.go("app:" + id) },
        make("span", { class: "tile-i" }, appFace(s, id, size), s.out(id) ? make("em", { class: "dot late" }) : "", count ? make("em", { class: "count" }, String(count)) : "", on ? make("em", { class: "run" }) : ""),
        make("b", { dir: "auto" }, app.name), big ? make("small", {}, line) : ""),
      on && !big ? press2("tile-x", { "aria-label": "Close " + app.name, onclick: () => this.shutApp(id) }, sym("x")) : "");
  }
  drawSide() {
    const s = this.space, closed = s.apps.filter(a => !this.open.includes(a.id)), n = s.unanswered(), need = s.agents.filter(a => s.state(a) === "late").length;
    const row = (name, view, icon, end) => press2("mw-row", { "aria-current": this.view === view, onclick: () => this.go(view) }, sym(icon), make("span", {}, name), end || "");
    this.side.replaceChildren(
      make("div", { class: "mw-scroll" }, make("p", { class: "mw-h" }, "Apps", make("span", {}, String(s.apps.length))),
        make("div", { class: "tiles4" }, ...closed.map(a => this.tileOf(a.id, 40))),
        this.open.length ? make("div", { class: "tiles4 opened4" }, ...this.open.map(id => this.tileOf(id, 40))) : "",
        make("p", { class: "mw-h" }, "Folders"), row("Artifacts", "folder:artifacts", "arts"), row(SPACE_NAME, "folder:", "dir", sym("pin")), ...this.beside.map(name => row(name, "folder:" + name, "dir")), make("p", { class: "mw-row off" }, sym("plus"), make("span", {}, "Add Folder…"))),
      make("div", { class: "mw-foot" },
        s.waiting().length ? press2("mw-card", { "aria-current": this.view === "waiting", onclick: () => this.go("waiting") }, make("b", {}, "Waiting"), make("small", {}, this.waitWords()), n ? make("em", { class: "badge" }, String(n)) : "") : "",
        press2("mw-card line", { "aria-current": this.view === "agents", onclick: () => this.go("agents") }, make("b", {}, "Agents"), make("small", {}, need ? make("i", { class: "dot late" }) : "", need ? `${need} need${need > 1 ? "" : "s"} you` : `${s.agents.length} on time`)),
        make("div", { class: "mw-dev", "aria-hidden": "true" }, sym("gear"), make("span", {}, sym("laptop"), this.words.here, sym("down")), sym("copy"))));
  }
  waitWords() {
    const all = this.space.waiting(), n = all.filter(w => !w.answer).length, done = all.length - n;
    return [n ? n === 1 ? "1 waits for you" : `${n} wait for you` : "", done ? `${done} answered` : ""].filter(Boolean).join(" · ");
  }
  drawHead() {
    const s = this.space, id = this.app, kind = this.view.split(":")[0], button = (name, label, act, props = {}) => press2("mb-i", { "aria-label": label, title: label, onclick: act, ...props }, sym(name));
    const nav = [button("back", "Back", () => this.step(-1), { disabled: this.at === 0 }), button("next", "Forward", () => this.step(1), { disabled: this.at === this.trail.length - 1 })];
    const title = id ? [appFace(s, id, 18), make("b", { dir: "auto" }, s.app(id).name), make("small", {}, SPACE_NAME + " › apps")] : [make("b", {}, kind === "home" ? "Home" : "")];
    const n = [...s.fresh].length, end = [];
    if (kind === "home") {
      if (n) end.push(press2("pill-n", { "aria-pressed": !!this.newOnly, title: this.newOnly ? "Show every app as it was" : "Dim the apps with nothing new", onclick: () => { this.newOnly = !this.newOnly; this.draw(); } }, make("i"), `${n} new`, make("span", { class: "long" }, " since you last looked")));
      else this.newOnly = false;
      const box = make("input", { type: "text", placeholder: "Filter Apps", "aria-label": "Filter Apps", value: this.filter, "data-key": "filter", oninput: () => { this.filter = box.value; this.draw(); } });
      end.push(make("label", { class: "field" }, sym("search"), box));
    }
    if (kind === "home" || kind === "waiting") end.push(button("photo", "Home Background", e => this.menu(e.currentTarget, "Home Background", Object.entries(GROUNDS.all).map(([k, g]) => [g.title, k === this.ground, () => { this.ground = k; this.draw(); }]))));
    if (id || kind === "agents") end.push(button("insp", this.inspOn ? "Hide Inspector" : "Show Inspector", () => { if (!id && !this.agent) this.agent = s.agents[0].id; this.toggle("insp"); }));
    if (id) end.push(button("more", "More", e => this.menu(e.currentTarget, "", [["Reload", false, () => this.guests[id].open()], [`Close ${s.app(id).name}`, false, () => { this.shutApp(id); this.go("home"); }]])));
    // The field keeps the keyboard while its letters redraw the desk.
    const typing = document.activeElement && document.activeElement.dataset.key === "filter" && this.head.contains(document.activeElement);
    this.head.replaceChildren(...nav, make("span", { class: "mw-title" }, ...title), make("span", { class: "mw-end" }, ...end));
    if (typing) { const box = $("input", this.head); if (box) { box.focus({ preventScroll: true }); box.setSelectionRange(99, 99); } }
  }

  home() {
    const s = this.space, q = this.filter.trim().toLowerCase(), all = s.apps.filter(a => a.name.toLowerCase().includes(q)), n = s.unanswered();
    const key = (k, words) => make("span", {}, make("b", {}, k), " " + words);
    return [make("div", { class: "desk" }, ...all.map(a => this.tileOf(a.id, 60, true)), all.length ? "" : make("p", { class: "nil" }, "No app has that name.")),
      make("div", { class: "dock", role: "group", "aria-label": "Dock" }, press2("dock-b", { "aria-label": "Search", onclick: () => this.palette() }, face("search", "#8e9097", 40)),
        n ? press2("dock-b", { "aria-label": "Waiting", onclick: () => this.go("waiting") }, face("tray", "#8e9097", 40), make("em", { class: "badge" }, String(n))) : "",
        this.open.length ? make("i", { class: "dock-l" }) : "", ...this.open.map(id => press2("dock-b", { "aria-label": s.app(id).name, onclick: () => this.go("app:" + id) }, appFace(s, id, 40), make("em", { class: "run" })))),
      this.foot(key)];
  }
  foot(key) { return make("div", { class: "desk-f", "aria-hidden": "true" }, make("span", {}, `On disk now: ${this.space.apps.length} apps · ${this.beside.length ? this.beside.length + 1 + " folders" : "1 folder"}`), make("span", { class: "keys" }, ...["Search", "Open an app", "Settings"].map((act, i) => key(this.words.keys[i], act)))); }

  agentsPage() {
    const s = this.space, late = s.agents.filter(a => s.state(a) === "late"), rest = s.agents.filter(a => s.state(a) !== "late"), bare = s.apps.length - new Set(s.agents.map(a => a.app)).size;
    const row = a => {
      const need = s.state(a) === "late", app = s.app(a.app);
      const el = make("div", { class: "ag" + (this.agent === a.id && this.inspOn ? " on" : "") },
        press2("ag-b", { "data-key": "a-" + a.id, "aria-label": a.name, disabled: !!this.only, onclick: () => { this.agent = a.id; this.show("insp", true); } }, face(a.icon, a.accent, 26), make("span", { class: "ag-n" }, make("b", {}, a.name), make("span", { class: "chip" }, appFace(s, a.app, 15), app.name)),
          make("span", { class: "ag-s" }, need ? [make("i", { class: "dot late" }), "Late"] : [make("i", { class: "dot ok" }), "On time"])),
        make("p", { class: "ag-w" }, make("span", {}, need ? `${app.name} › ${a.fills}: last changed ${ago(s.min - a.at)}` : `Wrote ${ago(s.min - a.at)} · due in ${span(a.at + a.every - s.min)}`), need ? press2("mb", { "data-key": "p-" + a.id, onclick: e => this.prompt(e.currentTarget, a) }, "Copy Prompt…") : ""));
      return el;
    };
    return [make("h3", { class: "mw-big" }, "Agents"), make("p", { class: "mw-sub" }, `${s.agents.length} agents · ${late.length ? `${late.length} need${late.length > 1 ? "" : "s"} you` : "all on time"}`),
      ...(late.length ? [make("p", { class: "mw-g" }, "Needs You"), ...late.map(row)] : []), ...(rest.length ? [make("p", { class: "mw-g" }, "On a Schedule"), ...rest.map(row)] : []),
      make("p", { class: "mw-more" }, sym("next"), `${bare} apps without an agent`)];
  }
  agentInspector() {
    const s = this.space, a = s.agents.find(x => x.id === this.agent), late = s.state(a) === "late", app = s.app(a.app);
    const facts = rows => make("dl", {}, ...rows.map(([k, v]) => make("div", {}, make("dt", {}, k), make("dd", {}, v))));
    return [make("div", { class: "in-h" }, face(a.icon, a.accent, 30), make("b", {}, a.name)), make("p", { class: "in-p" }, a.desc),
      make("p", { class: "pill-st" }, make("i", { class: "dot " + (late ? "late" : "ok") }), late ? "Late" : "On time"), late ? make("p", { class: "in-p" }, "Something it fills has not changed within what its card expects.") : "",
      make("hr"), facts([["Runs", `${a.runner} · ${this.words.inline}`], ["Expects", `At least every ${a.every / DAY} day${a.every > DAY ? "s" : ""}`], ["Due", late ? ago(s.min - a.at - a.every) : `in ${span(a.at + a.every - s.min)}`], ...(a.uses ? [["Uses", a.uses]] : []), ["Last write", ago(s.min - a.at)]]),
      make("hr"), make("b", { class: "in-t" }, "Fills"), make("p", { class: "in-f" }, make("i", { class: "dot " + (late ? "late" : "ok") }), make("span", {}, `${app.name} › ${a.fills}`), press2("lk", { onclick: () => this.go("app:" + a.app) }, "Open")),
      make("hr"), make("p", { class: "in-p" }, "artidir runs no agent. To change what this one does or when it runs, copy a prompt for it."), press2("mb", { onclick: e => this.prompt(e.currentTarget, a) }, "Copy Prompt…")];
  }
  prompt(from, a) {
    const s = this.space, words = `In artidir, the agent card main:agents/${a.id} is late: main:apps/${a.app}/${a.fills} last changed ${ago(s.min - a.at)}, and the card expects at least every ${a.every / DAY} day${a.every > DAY ? "s" : ""}. Find why it did not run, fix it, and run it once.`;
    this.sheet(from, make("b", {}, "Copy Prompt"), make("p", {}, "artidir runs nothing. Paste this into the agent that runs the task."), make("p", { class: "sheet-t" }, words),
      make("div", { class: "sheet-a" }, press2("mb", { onclick: () => this.shut() }, "Cancel"), press2("mb go", { onclick: async e => { const b = e.currentTarget; b.textContent = await copy(words) ? "Copied" : "Could Not Copy"; } }, "Copy Prompt")));
  }

  waitingPage() {
    const s = this.space, list = s.waiting(), who = { principal: "shell" };
    const act = w => {
      if (w.answer) return make("p", { class: "ans" }, sym(w.done ? "check" : "clock"), answered(w).replace("this Mac", this.words.inline));
      const one = (words, value, i) => press2("mb", { "data-key": `w-${w.id}-${i}`, onclick: () => s.answer(w, value, who) }, make("bdi", {}, words));
      return make("div", { class: "acts" }, ...(w.kind === "allow" ? [one("Allow", { allow: true }, 0), one("Don’t Allow", { allow: false }, 1)] : w.options.map((o, i) => one(o.text, { choice: [o.id] }, i))));
    };
    return [make("h3", { class: "mw-big" }, "Waiting"), make("p", { class: "mw-sub" }, this.waitWords()),
      ...list.map(w => make("div", { class: "wcard" }, appFace(s, w.app, 32), make("div", {}, make("p", { class: "wby" }, make("b", {}, s.app(w.app).name), ` · asked ${ago(w.asked)}`), make("p", { class: "wq", dir: "auto" }, w.title), act(w))))];
  }

  folder(path) {
    const s = this.space, [dir0, name] = path.split("/"), beside = this.beside.includes(dir0), files = s.folder(dir0);
    const crumbs = title => path && !beside ? make("p", { class: "crumbs" }, press2("lk2", { onclick: () => this.go("folder:") }, SPACE_NAME), " › ", make("b", {}, title)) : "";
    const dir = (name, words, act) => press2("fcard", { onclick: act }, make("span", { class: "dirf" }), make("span", {}, make("b", {}, name), make("small", {}, words)), sym("next"));
    const head = (title, body, desc) => [make("h3", { class: "mw-big" }, title), desc ? make("p", { class: "mw-sub" }, desc) : "", crumbs(title), ...body];
    if (path === "apps") return head("apps", [make("div", { class: "fcards" }, ...s.apps.map(a => press2("fcard", { onclick: () => this.go("app:" + a.id) }, appFace(s, a.id, 30), make("span", {}, make("b", { dir: "auto" }, a.name), make("small", {}, "App")), sym("next"))))]);
    if (path === "agents") return head("agents", [make("div", { class: "fcards" }, ...s.agents.map(a => press2("fcard", { onclick: () => { this.agent = a.id; this.go("agents"); } }, face(a.icon, a.accent, 30), make("span", {}, make("b", {}, a.name), make("small", {}, "Agent card")), sym("next"))))]);
    if (name) return [fileView(files.find(f => f.name === name), this.words.reveal)];
    const arts = path === "artifacts";
    if (path) return head(arts ? "Artifacts" : path, [make("div", { class: "fcards" }, ...files.map(f => press2("fcard", { onclick: () => this.go(`folder:${path}/${f.name}`) }, fileFace(f), make("span", {}, make("b", {}, f.label), make("small", {}, `${f.kind} · ${f.size}`)), sym("next"))))], arts ? "Single files your agents made for you to keep, a folder for each project" : "");
    return head(SPACE_NAME, [make("p", { class: "mw-g" }, "Folders"), make("div", { class: "fcards" }, dir("agents", `${s.agents.length} folders`, () => this.go("folder:agents")), dir("apps", `${s.apps.length} apps`, () => this.go("folder:apps")), dir("Artifacts", `${s.folder("artifacts").length} files`, () => this.go("folder:artifacts")), dir("notes", `${files.length} files`, () => this.go("folder:notes")))]);
  }

  appInspector() {
    const s = this.space, id = this.app, files = s.of(id), mine = s.log.filter(e => e.path.startsWith(`apps/${id}/`)), saves = [...files].filter(([f]) => f.startsWith("data/")), rules = [...files].filter(([f]) => f.startsWith("schemas/")).length;
    const facts = rows => make("dl", {}, ...rows.map(([k, v]) => make("div", {}, make("dt", {}, k), make("dd", {}, v)))), last = Math.max(...[...files.values()].map(h => h.at));
    const asked = this.past && this.past.entry;
    return [make("div", { class: "in-h" }, appFace(s, id, 36), make("span", {}, make("b", { dir: "auto" }, s.app(id).name), make("small", {}, "App"))), make("hr"),
      facts([["Kind", "App"], ["Folder", SPACE_NAME + " › apps"], ["Modified", files.size ? stamp(s.time(last)) : ""], ["Manifest", "Valid"]]), make("hr"),
      make("b", { class: "in-t" }, "Contract"), facts([["Entry", "app.html"], ["Data", `Writable · ${saves.length} file${saves.length === 1 ? "" : "s"}`], ["Schemas", rules ? `${rules} · all valid` : "None"]]), make("hr"),
      make("b", { class: "in-t" }, "Network"), make("p", { class: "in-p" }, "None: it asks to reach no host."), make("hr"),
      make("b", { class: "in-t" }, "Reports"), make("p", { class: "in-p" }, "Nothing reported."), make("hr"),
      make("b", { class: "in-t" }, "History"), mine.length ? make("ul", { class: "in-hist" }, ...mine.slice(0, 8).map(e => make("li", { class: e === asked ? "on" : "" }, make("b", {}, headline(e)), e.was ? press2("mb", { onclick: ev => this.restore(ev.currentTarget, e) }, "Restore…") : "",
        make("small", {}, e.path.split("/").pop()), make("small", {}, stamp(s.time(e.at))), press2("was-b", { onclick: () => this.showPast(e) }, sym("recents"), "Open As It Was")))) : make("p", { class: "in-p" }, "Nothing recorded yet."),
      make("p", { class: "in-n" }, "History keeps changes for 30 days, up to 512 MB in all.")];
  }
  restore(from, e) {
    const name = e.path.split("/").pop();
    this.sheet(from, make("b", {}, `Restore “${name}”?`), make("p", {}, "It becomes what it was before this change. What is there now goes to history."),
      make("div", { class: "sheet-a" }, press2("mb", { onclick: () => this.shut() }, "Cancel"), press2("mb go", { onclick: () => { this.shut(); this.leavePast(); this.space.put(e.path, e.was.text, { principal: "shell", op: "restore" }); } }, "Restore")));
  }

  /* ---- what floats over the window */
  sheet(from, ...body) {
    this.back = from.isConnected ? from : null;
    this.over.className = "mw-over on";
    this.over.replaceChildren(make("div", { class: "sheet", role: "dialog", "aria-modal": "true" }, ...body));
    $("button:last-child", this.over).focus({ preventScroll: true });
  }
  menu(from, title, rows) {
    const box = from.getBoundingClientRect(), all = this.win.getBoundingClientRect();
    this.back = from;
    this.over.className = "mw-over clear on";
    this.over.replaceChildren(make("div", { class: "menu", role: "menu", style: `top:${box.bottom - all.top + 4}px;right:${Math.max(8, all.right - box.right)}px` }, title ? make("p", {}, title) : "",
      ...rows.map(([words, on, act]) => press2("", { role: title ? "menuitemradio" : "menuitem", "aria-checked": title ? on : null, onclick: () => { this.shut(); act(); } }, title ? make("i", {}, on ? sym("tick") : "") : "", make("bdi", {}, words)))));
    $("button", this.over).focus({ preventScroll: true });
  }
  palette(first = "", { inside = false, quiet = false } = {}) {
    const s = this.space, box = make("input", { type: "text", "aria-label": "Search", placeholder: "Search apps, folders, files, and commands", value: first, autocomplete: "off", spellcheck: "false" }), list = make("div", { class: "pal-l" });
    let on = 0, rows = [];
    const check = press2("pal-c", { role: "checkbox", "aria-checked": String(inside), onclick: () => { inside = !inside; check.setAttribute("aria-checked", inside); on = 0; show(); box.focus(); } }, make("i"), "Search file contents");
    const show = () => {
      const q = box.value.trim().toLowerCase(), hit = t => t.toLowerCase().includes(q);
      const apps = inside ? [] : s.apps.filter(a => hit(a.name)).map(a => ({ group: "Apps", icon: appFace(s, a.id, 28), name: a.name, place: SPACE_NAME + " › apps", act: () => this.go("app:" + a.id) }));
      const notes = s.folder("notes").map(({ name: n, text, ...f }) => ({ group: inside ? "In files" : "Files", icon: fileFace({ ...f, name: n }), name: n, text, place: SPACE_NAME + " › notes", act: () => this.go("folder:notes/" + n) }));
      const files = inside ? q ? notes.filter(n => hit(n.text)).map(n => { const i = n.text.toLowerCase().indexOf(q); return { ...n, place: "…" + n.text.slice(Math.max(0, i - 24), i + 40).replace(/\s+/g, " ") + "…" }; }) : [] : notes.filter(n => hit(n.name));
      const pages = inside || q && !hit("agents") && !hit("waiting") ? [] : [["Agents", "agents", "people"], ["Waiting", "waiting", "tray"]].filter(([n]) => hit(n)).map(([n, v, i]) => ({ group: "Commands", icon: face(i, "#8e9097", 28), name: n, place: "Show", act: () => this.go(v) }));
      rows = [...apps.slice(0, q ? 8 : 5), ...files, ...pages];
      on = Math.min(on, Math.max(0, rows.length - 1));
      let group = "";
      list.replaceChildren(...rows.flatMap((r, i) => { const el = press2("pal-r", { "aria-current": i === on, onclick: r.act, onmousemove: () => { if (on !== i) { on = i; mark(); } } }, r.icon, make("span", {}, make("b", { dir: "auto" }, r.name), make("small", {}, r.place))); const out = r.group !== group ? [make("p", {}, r.group), el] : [el]; group = r.group; return out; }), rows.length ? "" : make("p", { class: "nil" }, inside && !q ? "Type a word to look for in Markdown, text, and JSON files." : "No results"));
    };
    const mark = () => $$(".pal-r", list).forEach((el, i) => { el.setAttribute("aria-current", i === on); if (i === on) { const top = el.offsetTop; if (top < list.scrollTop) list.scrollTop = top - 30; else if (top + el.offsetHeight > list.scrollTop + list.clientHeight) list.scrollTop = top + el.offsetHeight - list.clientHeight; } });
    box.addEventListener("input", () => { on = 0; show(); });
    box.addEventListener("keydown", e => {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); on = Math.max(0, Math.min(rows.length - 1, on + (e.key === "ArrowDown" ? 1 : -1))); mark(); }
      if (e.key === "Enter" && rows[on]) { e.preventDefault(); rows[on].act(); }
    });
    this.back = null;
    this.over.className = "mw-over on";
    this.over.replaceChildren(make("div", { class: "pal", role: "dialog", "aria-label": "Search" }, make("label", { class: "pal-in" }, sym("search"), box), list, make("div", { class: "pal-f" }, check, make("small", {}, "↑↓ to move, ↩ to open"), press2("mb", { onclick: () => this.shut() }, "Close"))));
    show();
    if (!quiet) box.focus({ preventScroll: true });
  }

  /* ---- what others do to the workspace, and the window follows */
  events() {
    const s = this.space, said = make("p", { class: "said", "aria-live": "polite" });
    const acts = [
      ["issue", "يكتب الوكيل عددًا جديدًا", () => { s.issue(); return "كتب الوكيل العدد 13 في ملفه. انظر سطر Morning Paper في النافذة، أو افتح التطبيق."; }, () => s.issued()],
      ["ask", "يسألك الوكيل", () => { s.ask(); return "أضاف الوكيل سؤالًا إلى ملف الانتظار، فزاد العدد بجانب Waiting."; }, () => s.waiting().length >= s.data.questions.length],
      ["day", "يمر يوم", () => { s.day(); return `مضى يوم. صار ${s.agents.filter(a => s.state(a) === "late").length === 1 ? "وكيل واحد متأخرًا" : s.agents.filter(a => s.state(a) === "late").length === 2 ? "وكيلان متأخرين" : "الوكلاء كلهم متأخرين"}، وتغيّرت أيقونات تطبيقاتهم.`; }],
      ["reset", "من البداية", () => { s.reset(); this.leavePast(); this.draw(); return ""; }],
    ];
    const bar = make("div", { class: "world" }, make("span", { class: "world-t" }, "ما يحدث خارج النافذة:"), ...acts.map(([key, words, act, done]) => { const b = press2("act", { onclick: () => { said.textContent = act(); } }, words); s.on(() => { if (done) b.disabled = done(); }); return b; }));
    this.el.append(bar, said);
  }
}

// A file as the built-in viewers show it: a page at work in a frame of its own with no script, a drawing,
// Markdown, or plain text; of any other format its kind and size, with what the app offers to do.
function fileView(file, act) {
  if (file.kind === "File") return make("div", { class: "shown-no" }, DOC(file.name), make("b", { dir: "auto" }, file.name), make("small", {}, `File · ${file.size}`), make("span", { class: "shown-a", "aria-hidden": "true" }, act));
  if (file.kind === "Page") return make("figure", { class: "shown page" }, make("iframe", { sandbox: "", srcdoc: file.text, title: file.name }));
  if (file.draw) return make("figure", { class: "shown " + file.kind.toLowerCase() }, make("img", { src: pictured(file), alt: file.name }));
  return file.kind === "Markdown" ? make("article", { class: "md" }, ...markdown(file.text)) : make("pre", { class: "raw", dir: "auto", tabindex: "0" }, file.text);
}
// A note's text as the reading pane shows it: headings, lists, and paragraphs.
function markdown(text) {
  const line = words => words.split(/(\*\*[^*]+\*\*|\[\[[^\]]+\]\])/).map(p => /^\*\*/.test(p) ? make("strong", {}, p.slice(2, -2)) : /^\[\[/.test(p) ? make("u", {}, p.slice(2, -2)) : p);
  return text.replace(/^---\n[\s\S]*?\n---\n/, "").trim().split(/\n{2,}/).map(block => {
    const head = block.match(/^(#+) (.*)/);
    if (head) return make(head[1].length === 1 ? "h4" : "h5", { dir: "auto" }, head[2]);
    if (/^[-*] /.test(block)) return make("ul", {}, ...block.split(/\n(?=[-*] )/).map(b => make("li", { dir: "auto" }, ...line(b.replace(/^[-*] (\[.\] )?/, "")))));
    return make("p", { dir: "auto" }, ...line(block.replace(/\n/g, " ")));
  });
}
