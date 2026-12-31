// An example app's own page: the app at work beside its files, and the
// requests about it. The file a press changed opens where it changed.
"use strict";

FIGS.app = el => {
  const s = space(), id = el.dataset.id, root = `apps/${id}/`, icon = root + (s.app(id).tile || "-");
  const screen = $(".screen", el), stage = $(".stage", el), list = $(".files", el), all = $$("button", list), body = $(".code", el), said = $("[data-said]", el), first = said.textContent;
  const guest = new Guest(s, id, { room: 900 });
  screen.append(guest.view);

  // A phone is 390 points wide, drawn smaller where the stage is short.
  const fit = () => screen.style.setProperty("--k", Math.min(1, (stage.clientHeight - 24) / 820, (stage.clientWidth - 24) / 406));
  new ResizeObserver(fit).observe(stage);
  const ons = $$("[data-on]", el);
  ons.forEach(b => b.addEventListener("click", () => { el.dataset.at = b.dataset.on; press(ons, b); fit(); }));

  /* its files */
  let on = null, shown = "";
  const row = entry => all.filter(b => entry.path.startsWith(root + b.dataset.file)).pop();
  const under = b => [...s.files].filter(([p]) => p === root + b.dataset.file || b.dataset.file.endsWith("/") && p.startsWith(root + b.dataset.file)).sort((a, b) => (a[0] === icon) - (b[0] === icon) || b[1].at - a[1].at || (a[0] < b[0] ? 1 : -1));
  const show = (b, entry) => {
    on = b; press(all, b);
    list.scrollLeft = b.offsetLeft - (list.clientWidth - b.offsetWidth) / 2;
    $(".holds", el).innerHTML = $("template", b).innerHTML;
    const [path, held] = entry ? [entry.path, entry.now] : under(b)[0] || [], text = held && typeof held.text === "string" ? held.text : null;
    const cut = text && text.split("\n", 161).slice(0, 160).map(l => l.length > 400 ? l.slice(0, 400) + "…" : l).join("\n");
    shown = path;
    $("[data-path]", el).textContent = path ? path.slice(root.length) : b.dataset.file;
    $("[data-rev]", el).textContent = held ? short(held.revision) : "";
    body.setAttribute("aria-label", path || b.dataset.file);
    body.replaceChildren(text === null ? make("p", { class: "none" }, held ? "صورة، لا نص." : "لا ملف هنا بعد.")
      : /\.json$/.test(path) ? lines(text, entry ? entry.was && typeof entry.was.text === "string" ? entry.was.text : "" : text)
      : make("ol", { class: "lines plain", dir: "ltr" }, cut.split("\n").map(l => make("li", { class: entry ? "new" : "" }, make("bdi", {}, l || " ")))));
    const mark = $(".lines .new", body);
    body.scrollTop = mark ? mark.offsetTop - Math.max(0, Math.min(48, (body.clientHeight - mark.offsetHeight) / 2)) : 0;
  };
  all.forEach(b => b.addEventListener("click", () => show(b)));

  // The last write is the one to look at, but not the icon's numbers, which
  // follow every save.
  const newest = () => s.log.find(e => e.path.startsWith(root) && e.path !== icon && e.now);
  let last = newest(), told = 0;
  s.on(() => {
    const now = newest();
    if (now && now !== last) {
      last = now;
      const b = row(now);
      // What the app does with an agent's file leaves the agent's words there.
      if (now.who.principal === "guest" && Date.now() - told > 2500) said.replaceChildren("حفظ التطبيق ", code(now.path.slice(root.length)));
      if (b) show(b, now);
    } else if (on && !shown) show(on);
  });

  /* what happens to it from outside */
  const agent = $("[data-agent]", el), take = $("[data-take]", el), asked = agent ? JSON.parse($("script", el).textContent) : {};
  // A file of the sample that waits for the agent to write it.
  let later = null;
  if (agent) agent.addEventListener("click", () => {
    const { then, writes = [] } = asked;
    agent.disabled = true; told = Date.now(); said.textContent = then;
    if (id === "morning-paper") return s.issue();
    for (const { file, text, into, item } of writes) {
      const held = into && parsed(s.files.get(root + file).text);
      if (into) held[into].unshift(item);
      s.put(root + file, into ? pretty(held) : text, { principal: "cli", by: "agent" });
    }
    if (later) s.put(root + asked.later, later, { principal: "cli", by: "agent" });
    // Of several, the one to look at is the file that was not there.
    const made = s.log.slice(0, writes.length).find(e => e.op === "create");
    if (made) show(row(made), made);
  });
  const given = () => { take.textContent = s.given ? "اسحب إذن المجلد" : "أعطه إذن المجلد"; };
  take.addEventListener("click", () => {
    s.given = !s.given; given(); guest.open();
    said.textContent = s.given ? "يقرأ التطبيق المجلد من جديد." : "لا يصل التطبيق إلى ملاحظة واحدة الآن.";
  });
  $("[data-again]", el).addEventListener("click", () => {
    s.reset(); last = newest(); given(); told = 0;
    if (agent) agent.disabled = false;
    said.textContent = first; show(all[0]);
  });
  s.load(id).then(bundle => {
    if (asked.later) { later = bundle.files[asked.later]; delete bundle.files[asked.later]; s.files.delete(root + asked.later); }
    given(); take.hidden = !Object.keys(bundle.folders).length; show(all[0]);
  });
};

FIGS.asks = el => {
  const tabs = $$("[data-ask]", el), all = $$(".r-ask", el);
  tabs.forEach((b, n) => b.addEventListener("click", () => { press(tabs, b); all.forEach((a, i) => { a.hidden = i !== n; }); }));
};
