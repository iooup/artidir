// The first page's cards: how its first screen opens, the grounds behind the
// windows, and the close-ups of one app, one page of the window, and one sheet
// in its light look. All of them show the page's one workspace (space.js).
"use strict";

/* the app's own pictures, each drawn once its card is near */
function grounds() {
  const near = new IntersectionObserver(seen => seen.filter(e => e.isIntersecting).forEach(({ target }) => {
    near.unobserve(target);
    const box = target.parentElement;
    let drawn = "", still;
    const draw = () => {
      const wide = box.clientWidth, tall = box.clientHeight, key = wide + "x" + tall;
      if (!wide || key === drawn) return;
      drawn = key;
      // `data-from` leaves out the picture's first points: Tide's shore ends in a straight edge.
      const from = +target.dataset.from || 0;
      Object.assign(target.style, { left: -from + "px", right: "auto", width: wide + from + "px" });
      GROUNDS.draw(target, target.dataset.ground, wide + from, tall);
      target.classList.add("on");
    };
    new ResizeObserver(() => { clearTimeout(still); still = setTimeout(draw, 90); }).observe(box);
    draw();
  }), { rootMargin: "500px" });
  $$(".field").forEach(c => near.observe(c));
}

/* A screen stands on its apps; once it is in sight, a pointer presses one, and
   it grows out of its icon. Whoever presses anything there first has the
   screen as it is. With less motion asked for, the app is open from the start. */
function opens(host, { tile, pane, open, after = 0 }) {
  if (calm.matches) return open();
  const hand = make("i", { class: "hand", "aria-hidden": "true" }), kinds = ["click", "keydown", "focusin"];
  let taken = false;
  const take = () => { taken = true; hand.remove(); };
  kinds.forEach(k => host.addEventListener(k, take, { capture: true, once: true }));
  const seen = new IntersectionObserver(async all => {
    if (!all.some(e => e.isIntersecting)) return;
    seen.disconnect();
    // What the app is made of comes while the apps are read, and is there at the press.
    wait(900).then(() => space().load("track-notes")).catch(() => {});
    await wait(1900 + after);
    const at = host.getBoundingClientRect(), mid = box => [box.x + box.width / 2 - at.x, box.y + box.height / 2 - at.y];
    if (!taken && tile() && at.width) {
      const [x, y] = mid(tile().getBoundingClientRect()), to = (dx, dy, s = 1) => `translate(${x + dx}px,${y + dy}px) scale(${s})`;
      host.append(hand);
      hand.animate([{ transform: to(150, 130), opacity: 0 }, { opacity: 1, offset: .3 }, { transform: to(0, 0), offset: .8, easing: "ease-in" }, { transform: to(0, 0, .8) }], { duration: 1000, easing: "cubic-bezier(.3,0,.2,1)", fill: "both" });
      await wait(800);
      if (tile()) tile().animate([{}, { transform: "scale(.84)" }], { duration: 200, easing: "ease-out", fill: "forwards" });
      await wait(220);
    }
    // Another way in was faster: the reader's own press, or the review they asked for.
    if (taken || !tile()) return take();
    const from = mid(tile().getBoundingClientRect());
    open();
    kinds.forEach(k => host.removeEventListener(k, take, { capture: true }));
    hand.remove();
    const box = pane.getBoundingClientRect(), now = mid(box);
    if (box.width) pane.animate([{ transform: `translate(${from[0] - now[0]}px,${from[1] - now[1]}px) scale(.12)`, clipPath: "inset(0 round 90px)", opacity: 0 }, { opacity: 1, offset: .3 }, { transform: "none", clipPath: "inset(0 round 0px)" }], { duration: 560, easing: "cubic-bezier(.2,.8,.2,1)" });
  }, { threshold: .4 });
  seen.observe(host);
}

/* the last file written under a folder, and its hash, lit as it changes */
function strip(el, root, first) {
  const s = space(), name = $("[data-name]", el), rev = $("[data-rev]", el), box = name.parentElement;
  let last;
  const draw = () => {
    const e = s.log.find(e => e.now && e.at >= 0 && e.path.startsWith(root) && e.path !== first.skip), path = e && s.files.has(e.path) ? e.path : first.path, held = path && s.files.get(path);
    if (held === last && last) return;
    name.textContent = path ? path.slice(path.indexOf("data/")).replace(/([0-9a-f]{6})[0-9a-f]{20,}/, "$1…") : first.none || "";
    name.dir = path ? "ltr" : "auto";
    rev.textContent = held ? short(held.revision) : "";
    if (e && held) { box.classList.remove("lit"); void box.offsetWidth; box.classList.add("lit"); }
    last = held || null;
  };
  s.on(draw); draw();
}

const made = FIGS.make;
Object.assign(FIGS, {
  /* one app, close */
  touch(el) {
    const s = space(), root = "apps/tasks/";
    $("[data-app]", el).append(new Guest(s, "tasks").view);
    strip(el, root + "data/", { path: root + "data/board.json", skip: root + s.app("tasks").tile });
  },

  /* what the agents ask, and the file an answer is */
  asked(el) {
    new MacWindow($("[data-win]", el), { only: "waiting" });
    strip(el, "apps/morning-paper/data/outbox/", { get none() { return space().waiting().some(w => w.done) ? "أخذ الوكيل الجواب." : "لا جواب بعد."; } });
  },

  /* whether each agent wrote on time */
  "on-time"(el) { new MacWindow($("[data-win]", el), { only: "agents" }); },

  /* the paper, in its light look */
  paper(el) {
    const s = space(), go = $("[data-go]", el), said = $("[data-said]", el), root = "apps/morning-paper/data/issues/";
    $("[data-sheet]", el).append(new Guest(s, "morning-paper", { theme: "light", room: 980 }).view);
    const draw = () => { go.disabled = s.issued(); said.textContent = go.disabled ? "وصل عدد جديد. اضغط السهم بجانب رقم العدد لتقرأه." : ""; };
    go.addEventListener("click", () => s.issue());
    s.on(draw); draw();
    strip(el, root, { get path() { return [...s.files.keys()].filter(p => p.startsWith(root)).sort().pop(); } });
  },

  /* the steps as a list: what a step does stands under the open one */
  make(el) {
    made(el);
    const said = $(".said", el), steps = $(".steps", el), under = () => { const on = $('[aria-pressed="true"]', steps); if (on) on.after(said); };
    new MutationObserver(under).observe(steps, { subtree: true, attributeFilter: ["aria-pressed"] });
    under();
  },
});
addEventListener("DOMContentLoaded", grounds);

// Where the bar takes two rows, it keeps the first while the page moves.
const bar = document.querySelector(".top"), thin = () => bar.classList.toggle("thin", scrollY > 90);
addEventListener("scroll", thin, { passive: true });
thin();
