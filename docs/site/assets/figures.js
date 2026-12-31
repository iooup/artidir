// The figures of the pages, and what they share. The ones that show an app at
// work show the page's workspace (workspace.js, space.js) on the two apps'
// screens (mac.js, phone.js), so a change made in one shows in all of them.
// The core refuses for the reasons the real one does and in its order
// (spec/refs-and-storage.md 5.1), and a revision is the SHA-256 of the exact
// bytes, so the revisions here are the ones `artidir put` prints for the same
// file.
"use strict";

const $ = (q, el = document) => el.querySelector(q);
const $$ = (q, el = document) => [...el.querySelectorAll(q)];
function make(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v == null || (v === false && !k.startsWith("aria-"))) continue;
    if (k === "class") el.className = v;
    else if (k === "html") el.innerHTML = v; // this file's own markup alone
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else el.setAttribute(k, v === true && !k.startsWith("aria-") ? "" : v);
  }
  el.append(...kids.flat().filter(k => k != null));
  return el;
}
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const wait = ms => new Promise(done => setTimeout(done, calm.matches ? 0 : ms));

/* ---------- SHA-256, so a page opened from the disk has it too ---------- */
const K = (() => {
  const out = [], frac = x => ((x - Math.floor(x)) * 2 ** 32) | 0;
  for (let n = 2; out.length < 64; n++) if (![...Array(n).keys()].slice(2).some(d => n % d === 0)) out.push([frac(Math.cbrt(n)), frac(Math.sqrt(n))]);
  return out;
})();
function sha256(held) {
  const bytes = typeof held === "string" ? new TextEncoder().encode(held) : held, size = ((bytes.length + 8 >> 6) + 1) * 64;
  const all = new Uint8Array(size), view = new DataView(all.buffer);
  all.set(bytes); all[bytes.length] = 0x80;
  view.setUint32(size - 8, Math.floor(bytes.length / 2 ** 29)); view.setUint32(size - 4, bytes.length << 3);
  let h = K.slice(0, 8).map(k => k[1]);
  const w = new Int32Array(64), r = (x, n) => x >>> n | x << 32 - n;
  for (let at = 0; at < size; at += 64) {
    for (let i = 0; i < 64; i++) w[i] = i < 16 ? view.getInt32(at + i * 4)
      : (r(w[i - 2], 17) ^ r(w[i - 2], 19) ^ w[i - 2] >>> 10) + w[i - 7] + (r(w[i - 15], 7) ^ r(w[i - 15], 18) ^ w[i - 15] >>> 3) + w[i - 16] | 0;
    let [a, b, c, d, e, f, g, z] = h;
    for (let i = 0; i < 64; i++) {
      const t = z + (r(e, 6) ^ r(e, 11) ^ r(e, 25)) + (e & f ^ ~e & g) + K[i][0] + w[i] | 0;
      const u = (r(a, 2) ^ r(a, 13) ^ r(a, 22)) + (a & b ^ a & c ^ b & c) | 0;
      z = g; g = f; f = e; e = d + t | 0; d = c; c = b; b = a; a = t + u | 0;
    }
    h = [a, b, c, d, e, f, g, z].map((x, i) => x + h[i] | 0);
  }
  return h.map(x => (x >>> 0).toString(16).padStart(8, "0")).join("");
}
const revision = text => "sha256:" + sha256(text);
const short = rev => rev.slice(0, 15) + "…";

/* ---------- the app's file ---------- */
const FILE = "data/list.json";
// The bytes an app's save leaves: the core re-indents JSON by two spaces and
// ends it with one newline.
const listOf = items => JSON.stringify({ version: 1, items }, null, 2) + "\n";
// A file of the app of prices, as the build put it in the workspace.
const prices = name => WORKSPACE.files["apps/prices/" + name];
const START = () => prices(FILE);

/* ---------- words and parts the figures share ---------- */
const code = text => make("bdi", { class: "mono", dir: "ltr" }, text);
const glyph = name => make("span", { class: "gx", html: `<svg class="g" aria-hidden="true"><use href="#g-${name}"/></svg>` });
const press = (buttons, on) => buttons.forEach(b => b.setAttribute("aria-pressed", String(b === on)));

// A line of JSON in its colors; each name keeps its own direction.
function paint(line) {
  const out = [];
  for (const [part, str] of line.matchAll(/("(?:[^"\\]|\\.)*")|\b(?:true|false|null|-?\d+(?:\.\d+)?)\b|[^"\w]+|\w+/g)) {
    const key = str && /^\s*:/.test(line.slice(line.indexOf(part) + part.length));
    out.push(str ? make("bdi", { class: key ? "k" : "s" }, part) : /^(true|false|null|-?\d)/.test(part) ? make("span", { class: "v " + part }, part) : part);
  }
  return out;
}
// A file with its lines numbered; the ones `was` did not hold are marked.
function lines(text, was = text) {
  // A comma that a new last line gives the one before it marks nothing.
  const cut = s => s.replace(/\n$/, "").split("\n"), bare = l => l.replace(/,$/, ""), now = cut(text), same = keep(cut(was).map(bare), now.map(bare));
  return make("ol", { class: "lines", dir: "ltr" }, now.map((l, i) => make("li", { class: same.has(i) ? "" : "new", "data-line": (l.match(/^ {4}"(.+)":/) || [])[1] }, make("span", {}, ...paint(l)))));
}
const PRICES = "apps/prices/" + FILE;
const itemsOf = text => { const held = parsed(text); return held && typeof held.items === "object" && held.items || {}; };
// The item that a change of the list added or changed.
const changedItem = ({ was, now }) => { const old = itemsOf(was.text); return Object.entries(itemsOf(now.text)).find(([n, v]) => JSON.stringify(old[n]) !== JSON.stringify(v))?.[0]; };
// The item nearest to the price its reader waits for, of those that have not reached it.
const nearest = items => Object.keys(items).filter(n => !items[n].bought && items[n].price > items[n].want).sort((a, b) => items[a].price - items[a].want - items[b].price + items[b].want)[0];
// Runs once, when the figure comes into view, unless the reader pressed
// something in it first.
function whenSeen(el, act) {
  if (!("IntersectionObserver" in self)) return;
  const eye = new IntersectionObserver(hits => { if (hits.some(h => h.isIntersecting)) { eye.disconnect(); act(); } }, { threshold: .55 });
  eye.observe(el); el.addEventListener("click", () => eye.disconnect(), { capture: true, once: true });
}
// The lines of `now` that `was` holds too, in order.
function keep(was, now) {
  const t = Array.from({ length: was.length + 1 }, () => new Uint16Array(now.length + 1));
  for (let i = was.length - 1; i >= 0; i--) for (let j = now.length - 1; j >= 0; j--) t[i][j] = was[i] === now[j] ? t[i + 1][j + 1] + 1 : Math.max(t[i + 1][j], t[i][j + 1]);
  const out = new Set();
  for (let i = 0, j = 0; i < was.length && j < now.length;) was[i] === now[j] ? (out.add(j++), i++) : t[i + 1][j] >= t[i][j + 1] ? i++ : j++;
  return out;
}

// Copies text, and says whether it did. The older way serves a browser that
// refuses the newer one.
async function copy(text) {
  try { await navigator.clipboard.writeText(text); return true; } catch {}
  const box = make("textarea", { style: "position:fixed;opacity:0" }), was = document.activeElement;
  box.value = text; document.body.append(box); box.select();
  let done = false;
  try { done = document.execCommand("copy"); } catch {}
  box.remove(); if (was) was.focus({ preventScroll: true });
  return done;
}
// A mark that goes along a wire, from the Mac (0) to the phone (1) or back,
// and stands where it stopped when it is to `stay`.
async function runs(wire, from, to) {
  const mark = $(".pk", wire), line = $(".line", wire).getBoundingClientRect(), rtl = getComputedStyle(wire).direction === "rtl";
  const at = p => ({ [line.width > line.height ? "left" : "top"]: (line.width > line.height && rtl ? 1 - p : p) * 100 + "%", opacity: 1 });
  mark.getAnimations().forEach(a => a.cancel());
  const going = mark.animate([at(from), { ...at(to), offset: .85 }, { ...at(to), opacity: 0 }], { duration: calm.matches ? 0 : 700, easing: "ease-in-out" });
  try { await going.finished; } catch {}
}
// What a press on a figure's own buttons does, by the button's name.
const deeds = (el, acts) => $$("[data-do]", el).forEach(b => b.addEventListener("click", () => acts[b.dataset.do](b)));
// The page's workspace as a Linux machine holds it: its agents start from systemd.
const onLinux = () => { for (const a of WORKSPACE.agents) a.runner = a.runner.replace(/launchd( script)?/, "systemd timer"); return space(); };

const FIGS = {
  /* the two apps' screens */
  phone(el) { new Phone(el); },
  window(el) { new MacWindow(el, { open: el.dataset.open || null, tools: "tools" in el.dataset }); },
  both(el) {
    const s = space(), sleep = $("[data-do=sleep]", el);
    new MacWindow($("[data-win]", el), { tools: true });
    new Phone($("[data-phone]", el));
    $(".world", el).insertBefore(sleep, $(".world .act:last-of-type", el));
    deeds(el, { sleep() { s.reach = !s.reach; s.tell(); } });
    s.on(() => { sleep.textContent = s.reach ? "ينام الـ Mac" : "يستيقظ الـ Mac"; });
    s.tell();
  },
  screens(el) {
    const all = $$("[data-tab]", el), phone = new Phone($("[data-phone]", el)), mark = () => press(all, all.find(b => b.dataset.tab === phone.tab));
    all.forEach(b => b.addEventListener("click", () => { if (phone.on) phone.leave(); phone.go(b.dataset.tab); }));
    const go = phone.go.bind(phone); phone.go = (...to) => { go(...to); mark(); };
    mark();
  },
  grant(el) {
    const s = space(), every = $("[data-every]", el), each = $$("[data-may]", el), phone = new Phone($("[data-phone]", el), { open: "prices" }), said = $(".said", el);
    const draw = () => {
      every.setAttribute("aria-checked", s.every);
      each.forEach(b => { b.setAttribute("aria-checked", s.every || s.may.has(b.dataset.may)); b.disabled = s.every; });
      said.textContent = phone.may("prices") ? "يكتب الهاتف الآن في «الأسعار»." : "يقرأ الهاتف «الأسعار»، ولا يكتب فيه.";
    };
    const again = () => { draw(); s.tell(); if (phone.guest) phone.guest.open(); };
    every.addEventListener("click", () => { s.every = !s.every; again(); });
    each.forEach(b => b.addEventListener("click", () => { const id = b.dataset.may; if (!s.may.delete(id)) s.may.add(id); again(); }));
    draw();
  },

  /* one app, and two who write it, each in a file of its own */
  live(el) {
    const JOURNAL = "apps/track-notes/data/track.json", REVIEW = "apps/track-notes/data/review.json", ar = document.documentElement.lang === "ar";
    // The journal of the last days, whatever the day this page is opened on.
    const before = n => { const d = new Date(); return new Date(d.getFullYear(), d.getMonth(), d.getDate() - n); }, two = n => String(n).padStart(2, "0"), key = d => `${d.getFullYear()}-${two(d.getMonth() + 1)}`, iso = d => `${key(d)}-${two(d.getDate())}`;
    const kept = [
      [1, "أنهيت التقرير. كتبت الخلاصة أولًا، ثم عرفت ما يلزم قبلها."],
      [3, "مشيت إلى العمل للمرة الثانية: 31 دقيقة."],
      [6, "ما زال التقرير متأخرًا، لأني أعيد كتابة صفحته الأولى."],
      [8, "مشيت إلى العمل أول مرة: 34 دقيقة. الحافلة أسرع، لكني وصلت مرتاحًا."],
    ], months = [];
    for (const [n, text] of kept) {
      const d = before(n);
      if (!months.length || months.at(-1).id !== key(d)) months.push({ id: key(d), year: d.getFullYear(), month: d.getMonth() + 1, intro: "", days: [] });
      months.at(-1).days.push({ id: iso(d), day: d.getDate(), end: null, label: "", text });
    }
    // Before the page's workspace is made, so that every screen of the page holds this journal.
    WORKSPACE.files[JOURNAL] = pretty({ version: 1, order: "desc", months });
    WORKSPACE.served = { ...WORKSPACE.served, "track-notes": ar ? "journal" : "journal-en" };

    const s = space(), file = $("[data-code]", el), log = $(".live-log", el), said = $(".live-said", el), ask = $("[data-ask]", el), tabs = $$("[data-file]", el), names = tabs[0].parentElement;
    // One workspace on two screens, so what one writes shows in the other.
    const win = $("[data-win]", el), hold = $("[data-phone]", el), mac = new MacWindow(win, { room: 620, insp: false }), phone = new Phone(hold);
    // Where there is room for one screen, the reader picks it.
    const set = $("[data-show]", el), picks = $$("[data-on]", el);
    picks.forEach(b => b.addEventListener("click", () => { set.dataset.show = b.dataset.on; press(picks, b); }));
    const named = d => new Intl.DateTimeFormat(ar ? "ar-u-nu-latn-ca-gregory" : "en-GB", { day: "numeric", month: "long" }).format(d);
    const wrote = (text, by) => make("p", { class: by }, text);

    // What the agent writes: only what the journal says, each quote word for word with its day.
    const review = () => {
      const days = parsed(s.files.get(JOURNAL).text).months.flatMap(m => m.days.map(d => ({ on: new Date(m.year, m.month - 1, d.day), text: d.text.trim() }))).filter(d => d.text).sort((a, b) => a.on - b.on);
      const said = words => days.find(d => d.text.includes(words)), own = days.filter(d => !kept.some(([, text]) => text === d.text)).pop(), sections = [];
      const late = said("ما زال التقرير متأخرًا"), done = said("أنهيت التقرير"), slow = said("34 دقيقة"), quick = said("31 دقيقة"), calm = "الحافلة أسرع، لكني وصلت مرتاحًا.";
      if (own) sections.push({ id: "last", title: "آخر ما كتبته", blocks: [{ type: "quote", text: own.text.split("\n")[0].slice(0, 240), cite: named(own.on) }] });
      if (late && done) sections.push({ id: "report", title: "التقرير انتهى حين بدأت من آخره", blocks: [{ type: "points", items: [{ label: "ما أخّره", text: "إعادة كتابة الصفحة الأولى.", cite: named(late.on) }, { label: "ما أنهاه", text: "كتابة الخلاصة أولًا.", cite: named(done.on) }] }] });
      if (slow && quick && slow.text.includes(calm)) sections.push({ id: "walk", title: "المشي: 34 دقيقة، ثم 31", blocks: [{ type: "quote", text: calm, cite: named(slow.on) }] });
      return sections.length && { version: 1, title: "الأيام الأخيرة", updated: iso(new Date()), scope: `من ${named(days[0].on)} إلى ${named(days.at(-1).on)}، مما كتبته في هذه اليوميات. كل نقل بنصّه، ومعه يومه.`, sections };
    };

    // The pane follows the app that is open: the file last written in it here, or before any the longest it holds.
    // Its icon's numbers follow every save, so they are never the one to look at.
    let at = "track-notes", on = null, shown = JOURNAL, last;
    const holds = path => path.startsWith(`apps/${at}/data/`) && path.endsWith(".json") && path !== `apps/${at}/${s.app(at).tile}`;
    const newest = () => s.log.find(e => e.now && e.at >= 0 && holds(e.path));
    const longest = () => [...s.files].filter(([path]) => holds(path)).sort((a, b) => b[1].text.length - a[1].text.length).map(([path]) => path)[0];
    const show = path => {
      if (at === "track-notes") press(tabs, tabs.find(b => path.endsWith(b.dataset.file)));
      else names.replaceChildren(make("p", {}, make("bdi", { dir: "ltr" }, path.slice(`apps/${at}/data/`.length)), make("small", {}, make("bdi", {}, s.app(at).name))));
      const held = s.files.get(path), e = newest(), mine = e && e.path === path && e.now === held ? e : null, box = file.parentElement;
      file.replaceChildren(held ? lines(held.text, mine ? mine.was ? mine.was.text : "" : held.text) : make("p", { class: "none" }, "لا ملف هنا بعد. ينشئه الوكيل حين تطلب مراجعة."));
      $("[data-rev]", el).textContent = held ? short(held.revision) : ""; $("[data-rev]", el).parentElement.hidden = !held;
      const line = $(".new", file) || $$("li", file).find(l => l.textContent.includes('"label":'));
      box.scrollTop = line ? line.offsetTop - 46 : 0;
    };
    const tell = (words, ...rows) => { said.textContent = words; log.replaceChildren(...rows); log.hidden = !rows.length; };
    const hint = () => tell(at === "track-notes" ? "اضغط «اليوم» في إحدى الشاشتين واكتب سطرًا. يُحفظ في الملف، ويظهر في الأخرى." : `ما تغيّره في «${s.app(at).name}» يُكتب في ملفاته، ويظهر هنا.`);
    s.on(() => {
      // Home, or a page of the window's own, leaves the file of the last app there.
      const moved = mac.app && mac.app !== on;
      if (moved) { on = at = mac.app; last = undefined; if (at === "track-notes") names.replaceChildren(...tabs); }
      const e = newest(), path = e ? e.path : longest(), leaf = path && path.split("/").pop();
      // An app that is still on its way holds no file yet, and tells once it does.
      if (!path || !moved && e === last && shown === path) return;
      last = e; shown = path; show(path);
      if (moved || !e) hint();
      else if (at !== "track-notes") tell(`كُتب في ${leaf}. المضيء هو ما تغيّر.`);
      else if (path === JOURNAL) tell(e.who.by === "iPhone" ? "كتبته على الهاتف، فحُفظ في track.json على الـ Mac، وظهر في النافذة." : "حُفظ ما كتبته في track.json على الـ Mac، وظهر على الهاتف.");
    });
    ask.addEventListener("click", async () => {
      ask.disabled = true;
      if (mac.app !== "track-notes") mac.go("app:track-notes");
      const me = wrote("راجع يومياتي: ما الذي تكرّر، وما الذي نجح؟ انقل كلامي بنصّه، ولا تغيّر اليوميات.", "me");
      tell("يقرأ الوكيل track.json.", me);
      // What was being typed is saved as the reader leaves the app.
      await wait(900);
      const held = s.files.get(REVIEW), now = review(), text = now && pretty(now);
      if (!now) tell("اكتب يومًا في التطبيق أولًا، ثم اطلب المراجعة.", me, wrote("لا أيام مكتوبة لأراجعها.", "bot"));
      else if (held && held.text === text) tell("اكتب يومًا جديدًا في التطبيق، ثم اطلب المراجعة من جديد.", me, wrote("لم يتغيّر شيء في يومياتك منذ آخر مراجعة.", "bot"));
      else {
        s.put(REVIEW, text, { principal: "cli", by: "agent" });
        tell("كتب الوكيل في review.json وحده، ووصلت المراجعة إلى التطبيق.", me, make("p", { class: "tool", dir: "ltr" }, `$ artidir put ${REVIEW} ${held ? "--base " + short(held.revision) : "--create"}`), wrote("كتبت المراجعة في ملفها، ولم أغيّر يومياتك.", "bot"));
      }
      ask.disabled = false;
    });
    tabs.forEach(b => b.addEventListener("click", () => show(b.dataset.file === "review.json" ? REVIEW : JOURNAL)));
    show(JOURNAL); tell("التطبيقات نفسها على الـ Mac وعلى iPhone.");
    opens(win, { tile: () => mac.view === "home" && $('[data-key="h-track-notes"] .tile-i', win), pane: mac.apps, open: () => mac.go("app:track-notes") });
    opens(hold, { tile: () => !phone.on && $('.ph-g [aria-label="Track Notes"] .tile-i', hold), pane: phone.app, open: () => phone.start("track-notes"), after: 500 });
  },

  /* a sentence, and the folder that comes of it, whose files say what they hold */
  make(el) {
    const { scaffold, files } = JSON.parse($("script", el).textContent), segs = $$("[data-seg]", el), talk = $("[data-talk]", el), made = $("[data-made]", el), holds = $("[data-holds]", el), who = $("[data-who]", el), next = $("[data-next]", el), said = $(".nav-r .said", el);
    const cmd = (line, out) => make("pre", { dir: "ltr" }, make("span", { class: "cmd" }, "$ " + line), out ? "\n" + out : "");
    const row = (name, size, act) => make(act ? "button" : "div", { class: "row", type: act && "button", onclick: act }, glyph(name.endsWith("html") ? "window" : "doc"), make("span", {}, name), make("small", {}, size.toLocaleString("en") + " B"));
    const says = [
      () => [make("p", { class: "me" }, "اصنع لي في artidir تطبيقًا لما أنوي شراءه: سعره اليوم، والسعر الذي أنتظره. وميّز لي ما وصل إلى سعري.")],
      () => [cmd("artidir scaffold blank apps/prices", "created apps/prices/ from blank:\n" + scaffold.map(([n, s]) => `  ${n}  ${s} bytes`).join("\n"))],
      () => [make("p", { class: "bot" }, "كتبت الصفحة، وقاعدة لملف البيانات. أفحصهما."), cmd("artidir check apps/prices --strict", "apps/prices  app  manifest valid\n0 errors, 0 warnings, 0 advisories")],
      () => [cmd("artidir open apps/prices"), make("p", { class: "bot" }, "التطبيق مفتوح أمامك. ويستطيع سكربت أن يكتب فيه أسعار اليوم.")],
    ];
    const words = ["تكتب ما تريد.", "ينسخ الوكيل قالبًا فارغًا يعمل.", "يعدّل الملفات لطلبك، ثم يفحصها.", "يفتحه في نافذتك. وهو بين تطبيقات النافذة في أول الصفحة."];
    let at = 0, turn = 0;
    const tell = f => { holds.textContent = f ? f.holds : ""; who.textContent = f ? "يكتبه: " + f.who : ""; };
    const show = n => {
      at = n; press(segs, segs[n]);
      talk.replaceChildren(...says.slice(0, n + 1).flatMap((f, i) => f().map(x => { if (i === n) x.classList.add("fresh"); return x; }))); talk.parentElement.scrollTop = n ? talk.scrollHeight : 0;
      const all = n < 2 ? [] : files.map(f => row(f.name, bytesOf(prices(f.name)).length, () => { turn++; press(all, all[files.indexOf(f)]); tell(f); }));
      made.replaceChildren(...(n === 0 ? [make("p", { class: "none", dir: "auto" }, "المجلد لم يُنشأ بعد.")] : n === 1 ? scaffold.map(([name, size]) => row(name, size)) : all));
      press(all, all[0]); tell(n > 1 && files[0]);
      said.textContent = words[n]; next.textContent = n === 3 ? "من البداية" : "التالي";
    };
    segs.forEach((b, i) => b.addEventListener("click", () => { turn++; show(i); }));
    next.addEventListener("click", () => { turn++; show((at + 1) % 4); });
    show(3);
    if (!calm.matches) whenSeen(el, async () => { const me = ++turn; for (let i = 0; i < 4; i++) { if (me !== turn) return; show(i); await wait(1900); } });
  },

  /* what each app adds: a program on a server every time, or a folder beside one core */
  grows(el) {
    const segs = $$("[data-seg]", el), show = b => {
      const n = Number(b.dataset.seg); press(segs, b); el.dataset.apps = n;
      $$("[data-times]", el).forEach(x => { x.textContent = "×" + n; });
      $$(".cells", el).forEach(c => c.replaceChildren(...Array.from({ length: n }, () => make("i"))));
    };
    segs.forEach(b => b.addEventListener("click", () => show(b))); show(segs[1]);
  },

  /* what an agent deleted, and the file as it was */
  undo(el) {
    const list = $("[data-list]", el), back = $("[data-back]", el), after = $("dl", el).lastElementChild, items = itemsOf(START()), gone = "حقيبة ظهر";
    const draw = done => { list.replaceChildren(make("ul", { class: "priced" }, Object.keys(items).filter(name => done || name !== gone).map(name => make("li", { class: done && name === gone ? "new" : "" }, name, make("small", {}, items[name].price.toLocaleString("en")))))); after.hidden = !done; back.textContent = done ? "من البداية" : "Restore…"; };
    back.addEventListener("click", () => draw(after.hidden)); draw(false);
  },

  /* one folder on the Mac, and the phone that opens it: the apps, or a folder of plain files */
  reach(el) {
    const s = space(), kinds = $$("[data-kind]", el), dirs = $$("[data-dir]", el), said = $("[data-said]", el), act = $("[data-go]", el), wire = $(".wire-h", el), next = {};
    const mac = new MacWindow($("[data-win]", el), { side: false, insp: false, folders: true }), phone = new Phone($("[data-phone]", el), { tab: "files", folders: true });
    const go = phone.go.bind(phone), start = phone.start.bind(phone);
    let last = s.log[0], dir = "Downloads", busy = false;
    const mark = at => {
      const apps = at === "apps";
      if (!apps) dir = at;
      press(kinds, kinds.find(b => b.dataset.kind === (apps ? "apps" : "folder"))); press(dirs, dirs.find(b => b.dataset.dir === at));
      act.textContent = apps ? "عدّل من الهاتف" : "افتح ملفًا"; act.dataset.go = apps ? "apps" : "folder";
    };
    // What the reader opens in the phone itself comes over the wire too.
    phone.start = id => { start(id); mark("apps"); runs(wire, 0, 1); said.textContent = `فُتح «${s.app(id).name}» بصفحته. قرأ الهاتف بياناته من الـ Mac.`; };
    phone.go = (tab, ...path) => {
      go(tab, ...path);
      const [at, name] = path[0] === "Mac" ? path.slice(1) : path;
      if (tab !== "files" || !at) return;
      mark(at);
      if (!name) return;
      runs(wire, 0, 1);
      said.textContent = s.folder(at).find(f => f.name === name).kind === "File" ? `«${name}» من صيغة لا يعرضها artidir، فترى نوعه وحجمه.` : `فُتح «${name}» كما هو، بلا تطبيق. قرأه الهاتف من الـ Mac.`;
    };
    const show = (at, ...name) => { if (phone.on) phone.leave(); mac.go("folder:" + [at, ...name].join("/")); phone.go("files", ...(s.data.folders[at] ? [] : ["Mac"]), at, ...name); if (!name.length) said.textContent = "المجلد نفسه على الشاشتين. افتح منه ما تشاء في الهاتف."; };
    kinds.forEach(b => b.addEventListener("click", () => { if (!busy) show(b.dataset.kind === "apps" ? "apps" : dir); }));
    dirs.forEach(b => b.addEventListener("click", () => { if (!busy) show(b.dataset.dir); }));
    act.addEventListener("click", async () => {
      if (busy) return;
      if (act.dataset.go === "folder") { const files = s.folder(dir), n = next[dir] || 0; next[dir] = n + 1; show(dir, files[n % files.length].name); return; }
      busy = true;
      mac.go("app:prices");
      if (phone.on !== "prices") { start("prices"); await wait(700); }
      // One press of the app's own + on the item nearest to its price, or of its − once none is left.
      const now = itemsOf(s.files.get(PRICES).text), near = nearest(now), name = near || Object.keys(now)[0], { want } = now[name], step = want >= 500 ? 50 : 10;
      await runs(wire, 1, 0);
      s.put(PRICES, listOf({ ...now, [name]: { ...now[name], want: near ? want + step : Math.max(0, want - step) } }), { principal: "guest", by: "iPhone" });
      busy = false;
    });
    s.on(() => {
      const e = s.log[0];
      if (e === last) return;
      last = e;
      const name = e.path === PRICES && e.was && changedItem(e);
      if (!name) return;
      const mine = e.who.by === "iPhone";
      said.textContent = mine ? `تغيّر «${name}» من الهاتف. كُتب في الملف على الـ Mac، فظهر في النافذة.` : `تغيّر «${name}» على الـ Mac، فظهر في الهاتف.`;
      if (!busy) runs(wire, mine ? 1 : 0, mine ? 0 : 1);
    });
    show(dir);
  },

  /* an app, and the files of a plain folder, on two phones */
  open(el) {
    const [app, file] = $$("[data-phone]", el), dirs = $$("[data-dir]", el);
    new Phone(app, { open: "prices" });
    const phone = new Phone(file, { tab: "files", folders: true }), go = phone.go.bind(phone);
    phone.go = (tab, ...path) => { go(tab, ...path); press(dirs, dirs.find(b => tab === "files" && path.includes(b.dataset.dir))); };
    const show = dir => { if (phone.on) phone.leave(); phone.go("files", ...(phone.beside.includes(dir) ? [] : ["Mac"]), dir); };
    dirs.forEach(b => b.addEventListener("click", () => show(b.dataset.dir)));
    show("Downloads");
  },

  /* where the files are, and which way each change goes */
  where(el) {
    const s = space(), wire = $(".mid-d", el), said = $(".says-d", el), acts = $$("[data-do]", el), plain = s.folder("notes");
    const list = ["prices", "list.json"], trip = [null, "weekend-trip.md"], issue = ["morning-paper", s.data.issue[0].file.split("/").pop()];
    const start = () => [list, ["morning-paper", "2026-10-08.json"], trip, [null, "booking.pdf"]].map(([app, name]) => ({ app, name, now: "" })), hint = said.textContent;
    let rows = start(), n = 0;
    const group = (rows, title) => [make("li", { class: "h", dir: "auto" }, title), ...rows.map(r => make("li", { class: r.now ? "now" : "" }, r.app ? appFace(s, r.app, 26) : fileFace(plain.find(f => f.name === r.name)), make("span", {}, r.name), r.now ? make("small", { dir: "auto" }, r.now) : ""))];
    const draw = busy => {
      for (const on of $$("[data-on]", el)) on.replaceChildren(...group(rows.filter(r => r.app), "بيانات تطبيقات"), ...group(rows.filter(r => !r.app), "ملفات عادية"));
      for (const b of acts) b.disabled = busy || (b.dataset.do === "agent" && rows.length > 4);
    };
    // A file written on the Mac: the row it has, or a new one on top.
    const fresh = ([app, name], now) => { rows.forEach(r => { r.now = ""; }); const row = rows.find(r => r.name === name); if (row) row.now = now; else rows.unshift({ app, name, now }); };
    deeds(el, {
      async agent() { fresh(issue, "جديد"); said.textContent = "كتبه الوكيل على الـ Mac، فظهر في الهاتف المتصل به."; draw(true); await runs(wire, 0, 1); draw(false); },
      async edit() { const file = [list, trip][n++ % 2]; draw(true); await runs(wire, 1, 0); fresh(file, "تغيّر"); said.textContent = `كُتب في «${file[1]}» على الـ Mac، لا في الهاتف.`; draw(false); },
      reset() { rows = start(); n = 0; said.textContent = hint; draw(false); },
    });
    draw(false);
  },

  /* a server that holds the data, the apps, and the agents, and the phone that opens it */
  serve(el) {
    const s = onLinux(), wire = $(".mid-d", el), said = $(".says-d", el), hint = said.textContent, reach = $("[data-do=reach]", el), agent = $("[data-do=agent]", el), shelf = name => $(`[data-shelf="${name}"]`, el);
    const base = [PRICES, "apps/morning-paper/data/issues/2026-10-08.json", "notes/weekend-trip.md", "notes/booking.pdf"], plain = s.folder("notes");
    let seen = s.log[0], rows = base, now = "";
    const file = path => {
      const parts = path.split("/"), name = parts.pop();
      return make("li", { class: path === now ? "now" : "" }, parts[0] === "apps" ? appFace(s, parts[1], 26) : fileFace(plain.find(f => f.name === name)), make("span", {}, make("bdi", {}, name), make("small", {}, parts.join("/") + "/")), path === now ? make("em", { dir: "auto" }, "كُتب الآن") : "");
    };
    const draw = () => {
      const last = s.log[0], by = last && last.who.by;
      if (last && last !== seen && (by === "iPhone" || last.path.includes("/issues/"))) {
        now = last.path;
        if (!rows.includes(now)) rows = [now, ...rows].slice(0, 4);
        const phone = by === "iPhone";
        said.textContent = phone ? `حُفظ «${now.split("/").pop()}» على الخادم. لا نسخة منه في الهاتف.` : "كتبه الوكيل على الخادم، فظهر في الهاتف.";
        runs(wire, phone ? 1 : 0, phone ? 0 : 1);
      }
      seen = last;
      shelf("data").replaceChildren(...rows.map(file));
      shelf("apps").replaceChildren(...s.apps.map(a => make("li", {}, appFace(s, a.id, 40), make("bdi", {}, a.name))));
      shelf("agents").replaceChildren(...s.agents.map(a => { const late = s.state(a) === "late"; return make("li", {}, face(a.icon, a.accent, 26), make("span", {}, make("bdi", {}, a.name), make("small", {}, a.runner)), make("em", { class: late ? "late" : "", dir: "auto" }, late ? "تأخر" : "في موعده")); }));
      el.dataset.off = !s.reach;
      reach.textContent = s.reach ? "ينقطع الخادم" : "يعود الخادم";
      agent.disabled = s.issued() || !s.reach;
    };
    new Phone($("[data-phone]", el), { place: "server" });
    deeds(el, {
      agent() { s.issue(); },
      reach() { s.reach = !s.reach; said.textContent = s.reach ? hint : "لا يقرأ الهاتف شيئًا حتى يعود الخادم."; s.tell(); },
      reset() { rows = base; now = ""; seen = null; s.reset(); said.textContent = hint; },
    });
    s.on(draw); draw();
  },

  /* what an app for the Linux desktop may look like: a drawing, of an app that is not built */
  desk(el) {
    const s = onLinux(), desk = $(".lx", el), all = $$("[data-seg]", el), said = $("[data-words]", el), ids = s.apps.map(a => a.id).sort();
    const words = { omarchy: "في Omarchy تتجاور النوافذ وتملأ الشاشة. افتح «الأسعار» وغيّر سعرًا، وانظر الملف بجانبه.", ubuntu: "في Ubuntu نافذة بشريط عنوان، وأيقونتها في شريط التطبيقات." };
    new MacWindow($("[data-win]", el), { words: { name: "نافذة artidir في التصوّر، تعمل", here: "This Computer", inline: "this computer", reveal: "Show in Files", keys: ["Ctrl K", "Ctrl 1–9", "Ctrl ,"] } });
    $(".lx-dock", el).append(...["dirf", "search", "gear"].map(sym), make("img", { src: "assets/snail.svg", alt: "" }));
    $(".lx-term", el).append(make("pre", {}, make("b", {}, "~/ArtidirSpace ❯ "), "ls apps\n" + ids.join("\n") + "\n", make("b", {}, "~/ArtidirSpace ❯ "), make("i")));
    let held = START();
    const draw = () => { const now = (s.files.get(PRICES) || { text: START() }).text; if (now !== held || !$("[data-file]", el).firstChild) $("[data-file]", el).replaceChildren(lines(now, held)); held = now; };
    const show = b => { press(all, b); desk.dataset.on = b.dataset.seg; said.textContent = words[b.dataset.seg]; };
    all.forEach(b => b.addEventListener("click", () => show(b))); show(all[0]);
    s.on(draw); draw();
  },

  /* a replace, step by step, and what is in the folder at each */
  seven(el) {
    const segs = $$("[data-seg]", el), steps = $$(".steps7 li", el), disk = $("[data-disk]", el), back = $("[data-back]", el), next = $("[data-next]", el), at = $("[data-at]", el);
    const held = itemsOf(START()), with1 = (name, change) => short(revision(listOf({ ...held, [name]: { ...held[name], ...change } }))), old = short(revision(START())), neu = with1("سماعة", { price: 879 }), mid = with1("شاشة", { want: 1250 });
    let n = 0, kase = "ok";
    const row = (icon, name, rev, cls, tag) => make("li", { class: cls || "" }, glyph(icon), make("span", {}, name), make("small", { class: "mono" }, rev), tag ? make("em", {}, tag) : "");
    const show = to => {
      const stop = kase === "conflict" ? 3 : 6; n = Math.max(0, Math.min(stop, to));
      const no = kase === "conflict" && n === 3, here = kase === "conflict" ? mid : old;
      steps.forEach((li, i) => { li.className = i < n ? "yes" : i === n ? no ? "no on" : "on" : ""; });
      const locked = n >= 2 && n < 6 && !no, temp = n === 4, done = n >= 5;
      disk.replaceChildren(
        make("div", { class: "d-h", dir: "ltr" }, glyph(locked ? "lock" : "dir"), make("b", {}, "prices/data"), make("small", {}, locked ? "مقفل" : "")),
        make("ul", { dir: "ltr" }, row("doc", "list.json", done ? neu : here, done ? "new" : no ? "bad-r" : "", done ? "الجديد" : ""), temp ? row("doc", ".artidir-tmp-…", neu, "tmp", "مؤقت") : ""),
        make("div", { class: "d-h", dir: "ltr" }, glyph("dir"), make("b", {}, "history")), make("ul", { dir: "ltr" }, done ? row("doc", "list.json", old, "new", "السابق") : make("li", { class: "nil" }, "—")),
        make("p", { class: "said" }, no ? ["الكاتب قرأ ", code(old), "، والملف الآن ", code(here), ". يتوقف الحفظ، ويعود إليه المحتوى الحالي."] : n < 4 ? "لم يتغيّر شيء على القرص بعد." : temp ? "القديم في مكانه حتى يكتمل الجديد." : n === 5 ? "لا تمر لحظة يكون فيها الملف نصف مكتوب." : ["الجواب: ", code(neu)]));
      back.disabled = n === 0; next.disabled = n === stop; at.textContent = `الخطوة ${n + 1} من 7`;
    };
    steps.forEach((li, i) => $("button", li).addEventListener("click", () => show(i)));
    back.addEventListener("click", () => show(n - 1)); next.addEventListener("click", () => show(n + 1));
    segs.forEach(b => b.addEventListener("click", () => { press(segs, b); kase = b.dataset.seg; show(kase === "conflict" ? 3 : 0); }));
    show(4);
  },

  /* who may do what, a row at a time */
  who(el) {
    const all = $$("[data-say]", el), say = $(".who-say", el), show = b => { press(all, b); $$("tbody tr", el).forEach(r => r.classList.toggle("on", r.contains(b))); say.innerHTML = `<b>${b.textContent}</b> ${b.dataset.say}`; };
    all.forEach(b => b.closest("tr").addEventListener("click", () => show(b))); show(all[1]);
  },

  /* the real sandbox, in the reader's own browser: the frame and the policy
     a guest gets (spec/rendering.md 2), and what the browser answers */
  jail(el) {
    const policy = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; connect-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'";
    const guest = `<!doctype html><meta http-equiv="Content-Security-Policy" content="${policy}"><script>
let rule="",told=()=>{};addEventListener("securitypolicyviolation",e=>{rule=e.effectiveDirective;told()});
const tries={fetch:async()=>(await fetch("https://example.com/"),"ok"),cookie:()=>document.cookie+"ok",storage:()=>indexedDB.open("notes")+"ok",parent:()=>parent.document.title,open:()=>{const w=open("https://example.com/");if(!w)throw{message:"null"};return"ok"}};
addEventListener("message",async e=>{const id=e.data;rule="";let out;try{out={ok:String(await tries[id]())}}catch(x){out={error:(x.name?x.name+": ":"")+x.message}}if(id==="fetch"&&!rule)await new Promise(r=>{told=r;setTimeout(r,500)});parent.postMessage({id,...out,rule},"*")});
parent.postMessage({ready:1},"*")<\/script>`;
    const frame = make("iframe", { sandbox: "allow-scripts", title: "إطار معزول", srcdoc: guest, class: "jail-frame", tabindex: "-1", "aria-hidden": "true" });
    const out = $(".out", el), layers = $$("[data-layer]", el), buttons = $$("[data-try]", el);
    addEventListener("message", e => {
      if (e.source !== frame.contentWindow || !e.data || !e.data.id) return;
      const b = buttons.find(b => b.dataset.try === e.data.id), by = e.data.rule ? "policy" : "frame";
      if (!b) return;
      out.replaceChildren(make("span", { class: "cmd" }, "> " + b.dataset.code + "\n"), make("span", { class: e.data.ok ? "ok" : "bad" }, e.data.ok || e.data.error), e.data.rule ? make("span", { class: "dim" }, `\nblocked by ${e.data.rule}`) : "");
      layers.forEach(l => l.classList.toggle("hit", !e.data.ok && l.dataset.layer === by));
      buttons.forEach(x => x.setAttribute("aria-pressed", x === b));
    });
    el.append(frame);
    buttons.forEach(b => b.addEventListener("click", () => frame.contentWindow.postMessage(b.dataset.try, "*")));
    // The first attempt runs by itself, so that the figure shows an answer.
    addEventListener("message", e => { if (e.source === frame.contentWindow && e.data && e.data.ready) buttons[0].click(); });
  },

  /* an agent's state, counted from its file */
  late(el) {
    const s = space(), range = $("input", el), say = $(".late-say", el), hours = n => n === 1 ? "ساعة" : n === 2 ? "ساعتين" : n <= 10 ? `${n} ساعات` : `${n} ساعة`;
    new MacWindow($("[data-win]", el), { only: "agents" });
    const draw = () => {
      const h = Math.round(s.min / 60), late = s.agents.filter(a => s.state(a) === "late").map(a => a.name), next = s.agents.filter(a => s.state(a) !== "late").sort((a, b) => a.at + a.every - b.at - b.every)[0];
      range.value = h; range.setAttribute("aria-valuetext", h ? "بعد " + hours(h) : "الآن");
      say.replaceChildren(make("b", {}, h ? `بعد ${hours(h)}. ` : "الآن. "), late.length ? "متأخر: " : "لا أحد متأخر.", make("bdi", {}, late.join(", ")), late.length ? "." : "", ...(next ? [" يليه ", make("bdi", {}, next.name), ` إن لم يكتب خلال ${hours(Math.max(1, Math.ceil((next.at + next.every - s.min) / 60)))}.`] : []));
    };
    range.addEventListener("input", () => s.to(Number(range.value) * 60));
    deeds(el, { write: () => s.issue(), reset: () => s.reset() });
    s.on(draw); draw();
  },

  /* a question, and the file that answers it */
  ask(el) {
    const s = space(), out = $("[data-out]", el), box = "apps/morning-paper/data/outbox/", [ask, run] = ["ask", "run"].map(k => $(`[data-do=${k}]`, el));
    new MacWindow($("[data-win]", el), { only: "waiting" });
    const draw = () => {
      const all = s.waiting(), last = s.log.find(e => e.path.startsWith(box) && e.now), one = last && all.find(w => last.path === box + w.ref + ".json");
      ask.disabled = all.length >= s.data.questions.length; run.disabled = !all.some(w => w.answer && !w.done);
      out.replaceChildren(...(last ? [make("p", { class: "f-name mono", dir: "ltr" }, last.path.slice(box.length, box.length + 12) + "….json"), lines(last.now.text.replace(/("(?:id|digest)": ")([^"]{14})[^"]*/g, "$1$2…")), make("p", { class: "note" }, one && one.done ? "عمل الوكيل، فقرأ الجواب وأخذه." : "لم يأخذه الوكيل بعد. يقرؤه حين يعمل.")] : [make("p", { class: "none" }, "لا جواب بعد. اضغط زرًا في السؤال.")]));
      $$(".lines li", out).forEach(li => li.classList.toggle("new", /"allow"|"choice"|"(early|late|none)"/.test(li.textContent)));
    };
    deeds(el, { ask: () => s.ask(), run: () => s.issue(), reset: () => s.reset() });
    s.on(draw); draw();
  },

  /* what each change replaced, and the file that Restore brings back */
  hist(el) {
    const s = space(), said = $(".said", el), drop = $("[data-do=drop]", el);
    const { insp } = new MacWindow($("[data-win]", el), { open: "prices", side: false, insp: true });
    // The inspector opens on its last part, the one this figure is about.
    new ResizeObserver((_, watch) => { const heads = $$(".in-t", insp); if (heads.length) { insp.scrollTop += heads.pop().getBoundingClientRect().top - insp.getBoundingClientRect().top - 14; watch.disconnect(); } }).observe(insp);
    const draw = () => {
      const last = s.log.find(e => e.path === PRICES), left = Object.keys(itemsOf(s.files.get(PRICES).text));
      drop.disabled = left.length < 2;
      said.textContent = last && last.op === "restore" ? "عاد الملف كما كان. والاستعادة نفسها سطر في السجل." : last && last.who.by === "cleaner" ? "حذف الوكيل بندًا. اضغط Restore… عند أول سطر تحت History." : "";
    };
    deeds(el, { drop() { const items = itemsOf(s.files.get(PRICES).text), gone = "حقيبة ظهر" in items ? "حقيبة ظهر" : Object.keys(items)[0]; delete items[gone]; s.put(PRICES, listOf(items), { principal: "cli", by: "cleaner" }); }, reset: () => s.reset() });
    s.on(draw); draw();
  },

  /* one address, and nothing past it */
  net(el) {
    const line = $(".net-line", el), wx = $("[data-wx]", el), show = yes => {
      $$("[data-net]", el).forEach(b => b.setAttribute("aria-pressed", String(yes) === b.dataset.net));
      line.replaceChildren("connect-src ", make("b", { class: yes ? "ok" : "bad" }, yes ? "https://api.weather.example wss://api.weather.example" : "'none'"));
      wx.replaceChildren(yes ? make("div", { class: "wx-on" }, make("b", {}, "21°"), make("span", {}, "الرياض، صافٍ")) : make("div", { class: "wx-off" }, make("b", {}, "—"), make("span", {}, "لا بيانات. لم يُسمح بالاتصال.")), make("ul", {}, make("li", { class: yes ? "yes" : "no" }, code("api.weather.example"), yes ? " مسموح" : " محجوب"), make("li", { class: "no" }, "أي موقع آخر", " محجوب")));
    };
    $$("[data-net]", el).forEach(b => b.addEventListener("click", () => show(b.dataset.net === "true")));
    show(false);
  },

  /* Home, with what agents wrote since the user last looked */
  home(el) {
    new MacWindow($("[data-win]", el), { insp: false });
  },

  /* the files of a plain folder, in the window */
  docs(el) {
    const mac = new MacWindow($("[data-win]", el), { insp: false, folders: true }), dirs = $$("[data-dir]", el);
    const show = b => { press(dirs, b); mac.go("folder:" + b.dataset.dir); };
    dirs.forEach(b => b.addEventListener("click", () => show(b)));
    show(dirs[1]);
  },

  /* search, as it is typed */
  find(el) {
    const win = new MacWindow($("[data-win]", el), { find: "أسعار" });
    $$("[data-q]", el).forEach(b => b.addEventListener("click", () => win.palette(b.dataset.q, { inside: b.dataset.q === "lake", quiet: true })));
  },

  /* questions: beside the list one answer always shows, below it each opens on its own */
  asks(el) {
    const all = $$("details", el), wide = matchMedia("(min-width:901px)");
    const fit = () => { all.forEach(d => d.setAttribute("name", wide.matches ? "ask" : "")); if (wide.matches && !all.some(d => d.open)) all[0].open = true; };
    all.forEach(d => $("summary", d).addEventListener("click", e => { if (wide.matches && d.open) e.preventDefault(); }));
    wide.addEventListener("change", fit); fit();
  },

  /* a window over another Mac's core */
  other(el) {
    const segs = $$("[data-seg]", el), all = JSON.parse($("script", el).textContent), show = b => {
      const k = b.dataset.seg, far = k === "studio"; press(segs, b); el.dataset.far = far;
      $("[data-dev]", el).textContent = far ? "artidir — Studio" : "artidir — This Mac"; $("[data-core-n]", el).textContent = far ? "Studio" : "This Mac"; $("[data-wire]", el).textContent = far ? "ssh studio artidir core --stdio" : "artidir core --stdio";
      $("[data-other]", el).replaceChildren(...all[k].map(id => make("div", {}, face(id, space().app(id).accent, 48), make("span", {}, space().app(id).name))));
    };
    segs.forEach(b => b.addEventListener("click", () => show(b))); show(segs[1]);
  },

};

/* ---------- the index that says where the reader is ---------- */
function follow(nav) {
  const links = $$("a[href^='#']", nav), parts = links.map(a => $(a.getAttribute("href")));
  const pick = () => { let at = -1; parts.forEach((p, i) => { if (p && p.getBoundingClientRect().top < innerHeight * .35) at = i; }); links.forEach((a, i) => i === at ? a.setAttribute("aria-current", "true") : a.removeAttribute("aria-current")); };
  addEventListener("scroll", pick, { passive: true }); pick();
}

// The other scripts of a page load first.
addEventListener("DOMContentLoaded", () => {
  for (const f of $$("[data-fig]")) FIGS[f.dataset.fig](f);
  $$("[data-follow]").forEach(follow);
  if (matchMedia("(max-width:900px)").matches) $$(".guide-n details").forEach(d => { d.open = false; });
  // What stands beside the button: a request, or a command.
  document.addEventListener("click", async ({ target }) => {
    const b = target.closest("[data-copy]");
    if (!b) return;
    b.textContent = await copy($("q,code", b.parentElement).textContent) ? "نُسخ" : "تعذّر النسخ";
    setTimeout(() => { b.textContent = "نسخ"; }, 1600);
  });
});
