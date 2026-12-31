// The page of artivaults: three folders of notes under the app, a note with
// two writers, and small apps that stand over folders of their own. Every
// part reads and writes the one workspace of space.js, so a word changed in
// the editor changes in the app too. The folders, and what agents wrote from
// them, are apps/<vaults>.json, which the build makes of docs/site/vaults.
"use strict";

let folders = null;
const openFolders = () => folders ||= (async () => {
  const s = space(), [answer] = await Promise.all([fetch(`apps/${(WORKSPACE.served || {}).vaults || "vaults"}.json`), s.load("artivaults")]);
  if (!answer.ok) throw answer;
  const vaults = await answer.json(), notes = {}, at = {}, shipped = s.bundles.artivaults;
  Object.assign(s, { vaults, notes, day: {} });
  s.fillNotes = id => {
    for (const f of Object.keys(notes[id])) { delete notes[id][f]; delete at[id][f]; }
    Object.assign(notes[id], vaults.notes[id]);
    for (const [f, days] of Object.entries(vaults.ages[id])) at[id][f] = -days * DAY;
  };
  for (const [id, name] of Object.entries(vaults.folders)) {
    notes[id] = {}; at[id] = {}; s.fillNotes(id);
    const folder = { name, files: notes[id], at: at[id] }, app = vaults.apps[id];
    s.apps.push(app ? { id, name: app.name, accent: app.accent } : { ...s.app("artivaults"), id });
    s.bundles[id] = app ? { html: app.html, files: {}, folders: { notes: folder } }
      : { html: vaults.html.replaceAll("{{first}}", vaults.first[id]), files: { ...Object.fromEntries(Object.entries(shipped.files).filter(([f]) => !f.startsWith("data/"))), ...vaults.screens[id] }, folders: { obsidian: folder } };
    if (app) s.day[id] = 0;
  }

  // What a file of an agent says of the notes it read, as they are now.
  s.say = (text, id) => text.replace(/\{\{ago:(\d+)\}\}/g, (_, n) => s.time(s.min - n)).replaceAll("{{now}}", s.time())
    .replace(/\{\{rev:([^}]+)\}\}/g, (_, f) => notes[id][f] ? revision(bytesOf(notes[id][f])) : "")
    .replace('"{{read}}"', () => JSON.stringify(Object.entries(notes[id]).map(([note, t]) => ({ note, revision: revision(bytesOf(t)) }))));
  s.today = id => { const { today, days } = vaults.days[id], n = s.day[id]; return pretty(parsed(s.say(JSON.stringify({ ...today, ...(n ? days[n - 1].today : {}) }), id))); };
  const seed = s.seed.bind(s);
  s.seed = id => {
    for (const [f, text] of Object.entries(vaults.screens[id] || {})) s.files.set(`apps/${id}/${f}`, s.held(s.say(text, id), s.min - 180, "disk"));
    if (vaults.days[id]) s.files.set(`apps/${id}/data/today.json`, s.held(s.today(id), s.min - 180, "disk"));
    seed(id);
  };
  // A note is saved: whoever reads its folder hears of it.
  s.note = (id, file, text) => {
    notes[id][file] = text; at[id][file] = s.min;
    const rev = revision(bytesOf(text));
    s.guests.forEach(g => { for (const [folder, { files }] of g.folders()) if (files === notes[id]) g.tell("notifications/artidir/changed", { folder, file, revision: rev }); });
    s.tell();
  };
  // One app, and the notes under it, as the page opened them.
  s.again = id => {
    for (const f of [...s.files.keys()]) if (f.startsWith(`apps/${id}/`)) s.files.delete(f);
    s.fillNotes(id); if (vaults.days[id]) s.day[id] = 0;
    s.seed(id);
    s.guests.forEach(g => { if (g.id === id) g.open(); });
    s.tell();
  };
  s.fill();
  return s;
})().catch(error => { folders = null; throw error; });
// A part of the page, drawn once the folders are here.
const overVaults = draw => async el => {
  let s;
  try { s = await openFolders(); } catch { $(".screen,.ed-in", el).replaceChildren(make("p", { class: "guest-no" }, "لم يصل التطبيق. حدّث الصفحة.")); return; }
  draw(el, s);
};

/* ---------- the app at work, on a folder the reader picks ---------- */
FIGS.vaults = overVaults((el, s) => {
  const { folders, later } = s.vaults, uses = $$("[data-use]"), stage = $(".stage", el), screen = $(".screen", el), list = $(".files", el), all = $$("button", list), body = $(".code", el), said = $("[data-said]", el), first = said.textContent, many = $(".many", el), agent = $("[data-agent]", el), take = $("[data-take]", el), ons = $$("[data-on]", el);
  const guests = {}, wrote = new Set();
  let id = null, on = null, shown = "", told = 0;
  const root = () => `apps/${id}/`;
  const fit = () => screen.style.setProperty("--k", Math.min(1, (stage.clientHeight - 24) / 820, (stage.clientWidth - 24) / 406));
  new ResizeObserver(fit).observe(stage);
  ons.forEach(b => b.addEventListener("click", () => { el.dataset.at = b.dataset.on; press(ons, b); fit(); }));

  // The files a row stands for: the notes of the folder, or files of the app.
  const under = b => (b.dataset.file === "notes" ? Object.entries(s.notes[id]).map(([f, text]) => [f, { text, at: s.bundles[id].folders.obsidian.at[f] }])
    : [...s.files].filter(([p]) => p === root() + b.dataset.file || b.dataset.file.endsWith("/") && p.startsWith(root() + b.dataset.file)).map(([p, h]) => [p.slice(root().length), h]))
    .sort((a, b) => b[1].at - a[1].at || (a[0] < b[0] ? 1 : -1));
  const show = (b, file, lit) => {
    on = b; press(all, b);
    list.scrollLeft = b.offsetLeft - (list.clientWidth - b.offsetWidth) / 2;
    $(".holds", el).innerHTML = $("template", b).innerHTML;
    const files = under(b), [path, held] = files.find(([p]) => p === file) || files[0] || [], notes = b.dataset.file === "notes";
    shown = path;
    $("[data-path]", el).replaceChildren(notes ? make("bdi", { class: "of-note", dir: document.dir }, `${folders[id]} / ${path}`) : path || b.dataset.file);
    $("[data-rev]", el).textContent = held ? short(revision(bytesOf(held.text))) : "";
    many.replaceChildren(...(files.length > 1 ? files.map(([p]) => make("button", { type: "button", "aria-pressed": String(p === path), onclick: () => show(b, p) }, make("bdi", {}, p.split("/").pop()))) : []));
    body.setAttribute("aria-label", path || b.dataset.file);
    body.replaceChildren(!held ? make("p", { class: "none" }, "لا ملف هنا بعد.")
      : /\.json$/.test(path) ? lines(held.text)
      : make("ol", { class: "lines plain" + (notes ? " note-t" : ""), dir: notes ? document.dir : "ltr" }, held.text.split("\n", 160).map(l => make("li", { class: lit ? "new" : "" }, make("bdi", {}, l.slice(0, 400) || " ")))));
    body.scrollTop = 0;
  };
  all.forEach(b => b.addEventListener("click", () => show(b)));

  const given = () => { take.textContent = s.given ? "اسحب إذن المجلد" : "أعطه إذن المجلد"; };
  const turn = use => {
    id = use; press(uses, uses.find(b => b.dataset.use === id));
    // On a phone the tabs have room for their names alone.
    $("[data-about]", el).textContent = $("[aria-pressed=true] span", uses[0].parentElement).textContent;
    if (!guests[id]) { guests[id] = new Guest(s, id, { room: 1000 }); screen.append(guests[id].view); }
    for (const [k, g] of Object.entries(guests)) g.view.hidden = k !== id;
    $("[data-folder]", el).textContent = folders[id];
    agent.disabled = wrote.has(id); said.textContent = first; given();
    show(all[0]);
  };
  uses.forEach(b => b.addEventListener("click", () => turn(b.dataset.use)));

  let last = s.log[0];
  s.on(() => {
    const now = s.log.find(e => e.path.startsWith(root()) && e.now);
    if (now && now !== last) {
      last = now;
      const name = now.path.slice(root().length), b = all.filter(b => name.startsWith(b.dataset.file)).pop();
      if (now.who.principal === "guest" && Date.now() - told > 2500) said.replaceChildren("حفظ التطبيق ", code(name));
      if (b) show(b, name, now.op === "create");
    } else if (on) show(on, shown);
  });
  agent.addEventListener("click", () => {
    const { file, text, topic, line, notes } = later[id], who = { principal: "cli", by: "notes-reader" }, brief = root() + "data/agent/brief.json", held = parsed(s.files.get(brief).text);
    wrote.add(id); agent.disabled = true; told = Date.now();
    held.topics.unshift({ title: topic, name: topic, vault: folders[id], line, notes });
    s.put(brief, pretty(held), who);
    s.put(root() + "data/screens/" + file, s.say(text, id), who);
    said.textContent = `صمّم الوكيل شاشة ثالثة: «${topic}». تجدها في قائمة الشاشات.`;
  });
  take.addEventListener("click", () => { s.given = !s.given; given(); Object.values(guests).forEach(g => g.open()); said.textContent = s.given ? "يقرأ التطبيق المجلد من جديد." : "لا يصل التطبيق إلى ملاحظة واحدة الآن."; });
  $("[data-again]", el).addEventListener("click", () => {
    wrote.delete(id);
    // The grant is one for the three folders, so each app opened without it opens again.
    if (!s.given) { s.given = true; Object.values(guests).forEach(g => g.open()); }
    s.again(id); turn(id);
  });
  turn("sleep");
});

/* ---------- a note with two writers ---------- */
FIGS.duet = overVaults((el, s) => {
  const id = "sleep", { note: FILE, study, gap, bed, last, ask, yours, agents } = s.vaults.duet, notes = s.notes[id];
  const talk = $("[data-talk]", el), pane = $(".ed-in", el), rev = $("[data-rev]", el), state = $("[data-state]", el), bar = $(".bar", el), segs = $$(".ed-h [data-as]", el), one = $("[data-one]", el), two = $("[data-two]", el);
  let base = notes[FILE], text = base, as = "edit", timer = 0, lit = new Set(), clash = false;
  const box = make("textarea", { "aria-label": FILE, spellcheck: "false" }), back = make("pre", { "aria-hidden": "true" });
  const paintMd = l => {
    const m = l.match(/^(#+ |- (?:\[.\] )?|\d+\. )?(.*)$/), head = /^#/.test(m[1] || ""), done = /\[x\]/.test(m[1] || "");
    return [m[1] ? make("span", { class: "m" }, m[1]) : "", make("span", { class: head ? "h" : done ? "x" : "" }, ...m[2].split(/(\[\[[^\]]+\]\])/).map(p => p.startsWith("[[") ? make("span", { class: "l" }, p) : p))];
  };
  const draw = () => {
    press(segs, segs.find(b => b.dataset.as === as));
    if (as === "edit") {
      back.replaceChildren(...text.split("\n").flatMap((l, i) => [i ? "\n" : "", make("span", { class: lit.has(i) ? "lit" : "" }, ...paintMd(l))]), "\n");
      if (box.value !== text) box.value = text;
      if (box.parentElement !== pane) pane.replaceChildren(back, box);
    } else pane.replaceChildren(make("div", { class: "rd" }, ...text.trim().split("\n").filter(Boolean).map(l => {
      const h = l.match(/^(#+) (.*)/), t = l.match(/^- \[(.)\] (.*)/);
      if (h) return make(h[1].length === 1 ? "h4" : "h5", {}, h[2]);
      if (!t && l.startsWith("- ")) return make("ul", { class: "plain" }, make("li", {}, l.slice(2)));
      if (!t) return make("p", {}, l);
      const at = text.split("\n").indexOf(l), tick = make("input", { type: "checkbox", "aria-label": t[2], onchange: () => { const all = text.split("\n"); all[at] = l.replace(/\[.\]/, t[1] === "x" ? "[ ]" : "[x]"); text = all.join("\n"); save(); } });
      tick.checked = t[1] === "x";
      return make("ul", {}, make("li", { class: t[1] === "x" ? "done" : "" }, tick, make("span", {}, t[2])));
    })));
    bar.hidden = !clash;
    const mark = $(".lit", back); if (mark && as === "edit") $(".ed", el).scrollTop = Math.max(0, mark.offsetTop - 200);
    rev.textContent = short(revision(bytesOf(notes[FILE])));
    state.textContent = clash ? "Not saved" : text === base ? "Saved" : "Edited";
  };
  const save = () => { clearTimeout(timer); if (notes[FILE] !== base) { clash = true; return draw(); } base = text; s.note(id, FILE, text); draw(); };
  box.addEventListener("input", () => { text = box.value; lit.clear(); draw(); clearTimeout(timer); if (!clash) timer = setTimeout(save, 2000); });
  box.addEventListener("keydown", e => { if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") { e.preventDefault(); save(); } });
  segs.forEach(b => b.addEventListener("click", () => { as = b.dataset.as; draw(); }));
  const take = () => { const was = text.split("\n"); base = text = notes[FILE]; clash = false; lit = new Set(text.split("\n").map((l, i) => was.includes(l) ? -1 : i)); draw(); };
  // A file changed on the disk is read again at once, unless words here wait to be saved.
  s.on(() => { if (notes[FILE] !== base && !clash && text === base) take(); });
  $("[data-mine]", el).addEventListener("click", () => { clash = false; base = notes[FILE]; save(); tell("بقي ما كتبته أنت. وحُفظت نسخة الوكيل في History قبل الكتابة فوقها."); });
  $("[data-theirs]", el).addEventListener("click", () => { take(); tell("أخذت ما كتبه الوكيل، وتركت سطرك."); });

  const tell = (...words) => { talk.append(make("p", { class: "did fresh" }, ...words)); talk.parentElement.scrollTop = 1e6; };
  one.addEventListener("click", async () => {
    one.disabled = true;
    const hours = notes[study].match(gap)[1];
    tell(make("b", {}, "قرأ"), ` ${study}: قبل النوم بـ ${hours} ساعة`);
    await wait(700);
    // The latest half hour that leaves that long before the bedtime of the plan.
    const now = notes[FILE], [, h, m] = now.match(bed), at = Math.floor(((+h + m / 60 - hours + 24) % 24) * 2) / 2, to = `${String(Math.floor(at)).padStart(2, "0")}:${at % 1 ? "30" : "00"}`;
    s.note(id, FILE, now.replace(new RegExp(last + ".*"), last + to));
    tell(make("b", {}, "عدّل سطرًا"), ` في ${FILE}: صارت آخر قهوة ${to}`);
  });
  two.addEventListener("click", async () => {
    two.disabled = true; as = "edit";
    talk.append(make("p", { class: "ask-b fresh" }, ask));
    const add = "\n- [ ] " + yours, at = text.replace(/\n+$/, "");
    for (let i = 1; i <= add.length; i++) { text = at + add.slice(0, i) + "\n"; draw(); await wait(28); }
    $(".ed", el).scrollTop = 1e6;
    s.note(id, FILE, notes[FILE].replace(/\n+$/, "") + `\n- [ ] ${agents}\n`);
    tell(make("b", {}, "أضاف سطرًا"), " وأنت تكتب سطرك");
    await wait(900); save();
  });
  $("[data-again]", el).addEventListener("click", () => { clearTimeout(timer); clash = false; lit.clear(); s.fillNotes(id); base = text = notes[FILE]; s.note(id, FILE, text); one.disabled = two.disabled = false; $$(".did,.ask-b:not(:first-child)", talk).forEach(p => p.remove()); draw(); });
  draw();
});

/* ---------- small apps, each over a folder of its own ---------- */
FIGS.over = overVaults((el, s) => {
  const { folders, days } = s.vaults, tabs = $$("[data-over]", el), asks = $$("[data-for]", el), screen = $(".screen", el), next = $("[data-day]", el), said = $("[data-said]", el), cells = { you: $("[data-you]", el), agent: $("[data-by]", el), page: $("[data-page]", el) }, guests = {};
  let id = null;
  const files = n => n % 100 >= 3 && n % 100 <= 10 ? `${n} ملفات` : `${n} ملفًا`;
  const cell = (at, head, path, words, hit) => { cells[at].replaceChildren(make("small", {}, head), typeof path === "string" ? code(path) : path, make("span", {}, words)); cells[at].classList.remove("hit"); if (hit) { void cells[at].offsetWidth; cells[at].classList.add("hit"); } };
  const draw = hit => {
    const { agent, page, days: all } = days[id], n = s.day[id], day = n ? all[n - 1] : {}, after = all[n], told = Object.keys(day.notes || day.edits || {}), file = told.length > 1 ? `${files(told.length)} جديدة` : told[0], held = s.files.get(`apps/${id}/data/today.json`);
    cell("you", file ? `${day.who} · ${day.did}` : "أنت · تكتب ملاحظاتك", make("bdi", { class: "of-note" }, folders[id], ...(file ? [" / ", make("bdi", {}, file)] : [])), file ? day.how || "في أي محرّر، قبل أن يعمل الوكيل." : `${files(Object.keys(s.notes[id]).length)} Markdown، كما هي.`, hit && file);
    cell("agent", `الوكيل · ${agent}`, `apps/${id}/data/today.json`, code(short(held.revision)), hit);
    cell("page", "الصفحة · تتغيّر وحدها", `apps/${id}/app.html`, page);
    next.disabled = !after; next.textContent = after && after.pass || "يمر يوم";
  };
  const turn = to => {
    id = to; press(tabs, tabs.find(b => b.dataset.over === id)); asks.forEach(a => { a.hidden = a.dataset.for !== id; });
    if (!guests[id]) {
      const g = guests[id] = new Guest(s, id, { room: 900 }); screen.append(g.view);
      // The folder taken from artivaults above stays with these: each app has its own grant.
      g.hear = message => { const was = s.given; s.given = true; try { Guest.prototype.hear.call(g, message); } finally { s.given = was; } };
    }
    for (const [k, g] of Object.entries(guests)) g.view.hidden = k !== id;
    draw(); said.textContent = next.disabled ? "" : `اضغط «${next.textContent}»، وانظر ما يتغيّر في الصفحة.`;
  };
  tabs.forEach(b => b.addEventListener("click", () => turn(b.dataset.over)));
  next.addEventListener("click", async () => {
    const mine = id, { today, days: all } = days[mine], day = all[s.day[mine]++];
    next.disabled = true;
    for (const [file, text] of Object.entries(day.notes || {})) s.note(mine, file, text);
    for (const [file, swaps] of Object.entries(day.edits || {})) s.note(mine, file, swaps.reduce((t, [was, now]) => t.replace(was, now), s.notes[mine][file]));
    said.textContent = `${day.who} ${day.did}. و${today.by} يقرؤها في الصباح.`;
    await wait(900);
    s.put(`apps/${mine}/data/today.json`, s.today(mine), { principal: "cli", by: "morning-reader" });
    if (id !== mine) return;
    said.textContent = "كتب الوكيل ملف اليوم، فتغيّرت الصفحة."; draw(true);
  });
  $("[data-again]", el).addEventListener("click", () => { s.again(id); turn(id); });
  s.on(() => { if (id && s.files.has(`apps/${id}/data/today.json`)) draw(); });
  turn("evidence");
});
