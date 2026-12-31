// The iPhone app, drawn from the page's workspace (space.js): its four tabs,
// what waits on top of Apps, an app at work on the whole screen, and what
// it shows when the Mac does not answer. What it writes goes to the same
// files the Mac window reads. `place` names the machine it is paired with.
"use strict";

class Phone {
  constructor(el, { open = null, tab = "apps", solo = false, folders = false, place = "Mac" } = {}) {
    this.el = el;
    this.space = space();
    this.tab = tab;
    this.solo = solo;
    this.place = place;
    this.beside = folders ? Object.keys(this.space.data.folders) : [];
    this.path = [];
    this.q = "";
    this.screen = make("div", { class: "ph-s", dir: "ltr", lang: "en" });
    this.page = make("div", { class: "ph-p" });
    this.bar = make("div", { class: "ph-bar" });
    this.app = make("div", { class: "ph-app" });
    this.tabs = make("div", { class: "ph-tabs" });
    this.sheet = make("div", { class: "ph-sheet" });
    this.screen.append(make("div", { class: "ph-top", "aria-hidden": "true" }, make("b", {}, "9:41"), make("span", { html: '<svg viewBox="0 0 66 14"><g fill="currentColor"><rect x="0" y="9" width="3" height="4" rx="1"/><rect x="5" y="6.500" width="3" height="6.500" rx="1"/><rect x="10" y="3.500" width="3" height="9.500" rx="1"/><rect x="15" y="1" width="3" height="12" rx="1"/><path d="M31 3.200c2.600 0 5 1 6.800 2.700l1.300-1.400A11.700 11.700 0 0 0 31 1.300c-3.100 0-6 1.200-8.100 3.200l1.300 1.400A9.800 9.800 0 0 1 31 3.200Zm0 3.700c1.600 0 3.100.6 4.200 1.600l1.300-1.400A8 8 0 0 0 31 5a8 8 0 0 0-5.500 2.100l1.300 1.400c1.100-1 2.600-1.600 4.200-1.600Zm0 3.500-2.300 0 2.300 2.500 2.300-2.500Z"/><rect x="45" y="1.500" width="17" height="11" rx="3.500"/><rect x="63.300" y="5" width="1.700" height="4" rx=".8"/></g></svg>' })),
      this.page, this.app, this.bar, this.tabs, this.sheet);
    this.body = make("div", { class: "ph", role: "group", "aria-label": "تطبيق artidir لـ iPhone، يعمل" }, this.screen);
    this.el.append(this.body);
    this.space.on(() => this.draw());
    new ResizeObserver(() => { this.screen.style.transform = `scale(${this.body.clientWidth / 402})`; }).observe(this.body);
    if (open) this.start(open); else this.draw();
  }
  get may() { return id => this.space.every || this.space.may.has(id); }

  start(id) {
    if (this.guest) this.guest.close();
    this.shut();
    this.on = id;
    this.space.fresh.delete(id);
    this.guest = new Guest(this.space, id, { who: { principal: "guest", by: "iPhone" }, may: () => this.may(id) });
    this.app.replaceChildren(this.guest.view);
    this.space.tell();
  }
  leave() { this.guest.close(); this.guest = this.on = null; this.draw(); }
  go(tab, ...path) { this.tab = tab; this.path = path; this.page.scrollTop = 0; this.draw(); }
  shut() { this.sheet.className = "ph-sheet"; this.sheet.replaceChildren(); }

  draw() {
    const s = this.space, n = s.unanswered(), top = this.page.scrollTop, held = document.activeElement === this.box;
    this.screen.dataset.app = !!this.on;
    this.app.hidden = !this.on;
    this.tabs.hidden = !!this.on;
    const round = (name, label, act, props = {}) => press2("rnd", { "aria-label": label, onclick: act, ...props }, sym(name));
    if (this.on) {
      const app = s.app(this.on);
      this.page.hidden = true;
      this.bar.replaceChildren(this.solo ? make("span", { class: "rnd", "aria-hidden": "true" }, sym("back")) : round("back", "Back", () => this.leave()), make("span", { class: "ph-t" }, appFace(s, this.on, 25), make("b", { dir: "auto" }, app.name)),
        make("span", { class: "cap" }, press2("", { "aria-label": "Info", onclick: () => this.info() }, sym("info")), press2("", { "aria-label": "Reload", title: "Reload", onclick: () => this.guest.open() }, sym("moreo"))));
      return;
    }
    this.page.hidden = false;
    const inside = this.path.length;
    this.bar.replaceChildren(...(inside ? [round("back", "Back", () => this.go(this.tab, ...this.path.slice(0, -1)))] : this.tab === "apps" ? [
      press2("cap mac", { "aria-label": "Workspaces", onclick: () => this.spaces() }, sym("display"), this.place, make("i", { class: "dot " + (s.reach ? "ok" : "off") }), sym("down")), make("span", { class: "rnd blue", "aria-hidden": "true" }, sym("gear"))] : []));
    const tab = (name, words, icon, badge) => press2("", { "aria-pressed": this.tab === name, onclick: () => this.go(name) }, sym(icon), words, badge ? make("em", { class: "badge" }, String(badge)) : "");
    this.tabs.replaceChildren(make("div", { class: "tabs" }, tab("apps", "Apps", "grid", s.reach ? n : 0), tab("agents", "Agents", "people"), tab("files", "Files", "dirf")), press2("rnd big", { "aria-label": "Search", "aria-pressed": this.tab === "search", onclick: () => { this.go("search"); this.box.focus({ preventScroll: true }); } }, sym("search")));
    const views = { apps: () => inside ? this.waiting() : this.home(), agents: () => this.agents(), files: () => inside ? this.folder(this.path) : this.files(), search: () => this.search() };
    this.page.replaceChildren(...(s.reach || this.tab === "search" ? views[this.tab]() : [make("h3", {}, { apps: "Apps", agents: "Agents", files: "Files" }[this.tab]), make("div", { class: "ph-off" }, make("i", { class: "spin" }), make("p", {}, `Connecting to “${this.place}”…`))]));
    this.page.scrollTop = top;
    if (held && this.tab === "search") this.box.focus({ preventScroll: true });
  }

  needs() { const late = this.space.agents.filter(a => this.space.state(a) === "late").length; return [late, this.space.agents.length - late]; }
  home() {
    const s = this.space, all = s.waiting(), n = all.filter(w => !w.answer).length, [late, fine] = this.needs();
    return [make("h3", {}, "Apps"),
      all.length ? press2("ph-c", { onclick: () => this.go("apps", "waiting") }, sym("tray"), make("span", {}, make("b", {}, "Waiting"), n < all.length ? make("small", {}, `${all.length - n} answered`) : ""), n ? make("em", { class: "badge" }, String(n)) : "", sym("next")) : "",
      press2("ph-c slim", { onclick: () => this.go("agents") }, make("span", { class: "faces" }, ...s.agents.map(a => face(a.icon, a.accent, 27)), late ? make("i", { class: "dot late" }) : ""), make("span", {}, late ? make("b", {}, `${late} need${late > 1 ? "" : "s"} you`) : "", late && fine ? " · " : "", fine ? `${fine} on time` : ""), sym("next")),
      make("div", { class: "ph-g" }, ...s.apps.map(a => { const t = s.tile(a.id); return press2("", { "aria-label": a.name, onclick: () => this.start(a.id) }, make("span", { class: "tile-i" }, appFace(s, a.id, 60), s.out(a.id) ? make("em", { class: "dot late" }) : "", t.count ? make("em", { class: "count" }, String(t.count)) : ""), make("b", { dir: "auto" }, a.name), make("small", {}, t.line)); }))];
  }
  waiting() {
    const s = this.space, all = s.waiting(), n = all.filter(w => !w.answer).length, who = { principal: "device", by: "iPhone" };
    const words = [n ? n === 1 ? "1 waits for you" : `${n} wait for you` : "", all.length - n ? `${all.length - n} answered` : ""].filter(Boolean).join(" · ");
    return [make("h3", {}, "Waiting"), make("p", { class: "ph-sub" }, words), ...all.map(w => make("div", { class: "ph-w" }, make("div", { class: "ph-wh" }, appFace(s, w.app, 38), make("span", {}, make("b", { class: "blue" }, s.app(w.app).name), make("small", {}, `asked ${ago(w.asked)}`))), make("p", { class: "wq", dir: "auto" }, w.title),
      w.answer ? make("p", { class: "ans" }, sym(w.done ? "check" : "clock"), answered(w).replace("a device you added", `a device the ${this.place} added`).replace("this Mac", `this ${this.place}`)) : !this.may(w.app) ? make("p", { class: "ans" }, sym("info"), "This iPhone may not change this app.")
        : make("div", { class: "acts" }, ...(w.kind === "allow" ? [["Allow", { allow: true }], ["Don’t Allow", { allow: false }]] : w.options.map(o => [o.text, { choice: [o.id] }])).map(([t, v], i) => press2("pillb" + (i ? "" : " go"), { onclick: () => s.answer(w, v, who) }, make("bdi", {}, t))))))];
  }
  agents() {
    const s = this.space, [late, fine] = this.needs(), due = Math.min(...s.agents.map(a => a.at + a.every - s.min).filter(n => n > 0));
    const stat = (value, words, dot) => make("div", {}, make("b", {}, dot ? make("i", { class: "dot " + dot }) : "", value), make("small", {}, words));
    const card = a => {
      const out = s.state(a) === "late", app = s.app(a.app), gone = s.min - a.at;
      return make("div", { class: "ph-a" }, make("div", { class: "ph-ah" }, face(a.icon, a.accent, 38), make("span", {}, make("b", {}, a.name), make("small", {}, a.desc)), make("em", { class: "chip" }, make("i", { class: "dot " + (out ? "late" : "ok") }), out ? "Late" : "On time")),
        out ? make("p", {}, make("b", {}, `${app.name} › ${a.fills}`), `: last changed ${ago(gone)}`) : "", make("div", { class: "ph-m" }, `Wrote ${ago(gone)}`, make("i", { class: out ? "late" : "" }, make("u", { style: `width:${Math.min(100, gone / a.every * 100)}%` })), out ? `Was due ${ago(gone - a.every)}` : `Due in ${span(a.every - gone)}`),
        press2("chip", { onclick: () => this.start(a.app) }, appFace(s, a.app, 17), app.name), make("small", {}, (this.place === "Mac" ? "This Mac · " : "") + a.runner));
    };
    const outs = s.agents.filter(a => s.state(a) === "late"), rest = s.agents.filter(a => s.state(a) !== "late");
    return [make("h3", {}, "Agents"), make("div", { class: "ph-n" }, stat(String(s.agents.length), "Agents"), stat(String(fine), "On Time", "ok"), stat(String(late), late === 1 ? "Needs You" : "Need You", late ? "late" : ""), stat(isFinite(due) ? due < DAY ? span(due).replace(/ hours?/, "h").replace(/ minutes?/, "m") : span(due).replace(/ days?/, "d") : "—", "Next Due")),
      ...(outs.length ? [make("h4", {}, "Needs You"), ...outs.map(card)] : []), ...(rest.length ? [make("h4", {}, "Others"), ...rest.map(card)] : [])];
  }
  files() {
    const row = (name, words) => press2("ph-r", { onclick: () => this.go("files", name) }, make("span", { class: "dirf" }), make("span", {}, make("b", {}, name), make("small", {}, words)), sym("next"));
    return [make("h3", {}, "Files"), row(this.place, "On your network"), ...this.beside.map(name => row(name, "Read only")), this.beside.length || this.place !== "Mac" ? "" : make("p", { class: "ph-note" }, "Folders beside the workspace show here once “Mac” gives them to this iPhone, in Settings › Devices on the Mac.")];
  }
  folder(path) {
    const s = this.space, [dir, name] = path[0] === this.place ? path.slice(1) : path, files = s.folder(dir);
    const card = (icon, title, words, act) => press2("ph-f", { onclick: act }, icon, make("b", { dir: "auto" }, title), make("small", {}, words)), deeper = to => () => this.go("files", ...path, to), folder = () => make("span", { class: "dirf" });
    if (!dir) return [make("h3", {}, this.place), make("div", { class: "ph-fs" }, card(folder(), "agents", `${s.agents.length} folders`, () => this.go("agents")), card(folder(), "apps", `${s.apps.length} apps`, deeper("apps")), card(folder(), "Artifacts", `${s.folder("artifacts").length} files`, deeper("artifacts")), card(folder(), "notes", `${files.length} files`, deeper("notes")))];
    if (dir === "apps") return [make("h3", {}, "apps"), make("div", { class: "ph-fs" }, ...s.apps.map(a => card(appFace(s, a.id, 36), a.name, "App", () => this.start(a.id))))];
    if (!name) return [make("h3", {}, dir === "artifacts" ? "Artifacts" : dir), make("div", { class: "ph-fs" }, ...files.map(f => card(fileFace(f), f.label, `${f.kind} · ${f.size}`, deeper(f.name))))];
    return [fileView(files.find(f => f.name === name), "Share a Copy…")];
  }
  search() {
    if (!this.box) {
      this.box = make("input", { type: "text", "aria-label": "Search", placeholder: "Search", autocomplete: "off" });
      this.box.addEventListener("input", () => { this.q = this.box.value; this.hits(); });
      this.found = make("div");
    }
    this.hits();
    return [make("label", { class: "ph-in" }, sym("search"), this.box), this.found];
  }
  hits() {
    const s = this.space, q = this.q.trim().toLowerCase(), row = (icon, name, place, act) => press2("ph-r", { onclick: act }, icon, make("span", {}, make("b", { dir: "auto" }, name), make("small", {}, place)), sym("next"));
    if (!q) { this.found.replaceChildren(make("div", { class: "ph-off" }, sym("search"), make("b", {}, "Search the workspace"), make("p", {}, "Find apps, folders, and files by name."))); return; }
    const apps = s.apps.filter(a => a.name.toLowerCase().includes(q)), notes = s.folder("notes").filter(f => f.name.toLowerCase().includes(q));
    this.found.replaceChildren(...(apps.length ? [make("h4", {}, "Apps"), ...apps.map(a => row(appFace(s, a.id, 34), a.name, this.place + " › apps", () => this.start(a.id)))] : []),
      ...(notes.length ? [make("h4", {}, "Files"), ...notes.map(f => row(fileFace(f), f.name, this.place + " › notes", () => this.go("files", this.place, "notes", f.name)))] : []), apps.length || notes.length ? "" : make("p", { class: "ph-note" }, "No results"));
  }

  up(...body) {
    this.sheet.className = "ph-sheet on";
    this.sheet.replaceChildren(make("div", { role: "dialog", "aria-modal": "true" }, ...body));
    $("button", this.sheet).focus({ preventScroll: true });
  }
  info() {
    const s = this.space, files = s.of(this.on), app = s.app(this.on), facts = (title, rows) => make("section", {}, title ? make("h4", {}, title) : "", make("dl", {}, ...rows.map(([k, v]) => make("div", {}, make("dt", {}, k), make("dd", { dir: "auto" }, v)))));
    this.up(make("header", {}, make("b", { dir: "auto" }, app.name), press2("rnd", { "aria-label": "Done", onclick: () => this.shut() }, sym("x"))),
      facts("", [["Where", this.place + " › apps"], ["Modified", ago(s.min - Math.max(...[...files.values()].map(h => h.at)))], ["Manifest", "Valid"]]),
      facts("Contract", [["Entry", "app.html"], ["Saves to data/", this.may(this.on) ? `Writable · ${[...files.keys()].filter(f => f.startsWith("data/")).length} files` : "Read-only"]]), facts("Network", [["None", "Apps have no network on iOS."]]));
  }
  spaces() {
    this.up(make("header", {}, make("b", {}, "Workspaces"), press2("rnd", { "aria-label": "Done", onclick: () => this.shut() }, sym("x"))),
      make("section", {}, make("h4", {}, "Over your network"), make("dl", {}, make("div", {}, make("dt", { class: "ph-sp" }, sym("display"), make("span", {}, make("b", {}, this.place), make("small", {}, this.space.reach ? "Connected" : "Connecting…"))), make("dd", { class: "blue" }, sym("tick"))))));
  }
}
