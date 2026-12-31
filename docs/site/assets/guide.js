// The guide's behavior: copy buttons, sentences to copy, the MCP
// configuration a reader copies, figures that show one panel at a time, and
// syntax colors. The words are in each page's markup; this adds only controls
// and colors, and shows or hides what is there. The links to the pages before
// and after this one follow the list at its side.
(() => {
"use strict";
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
const esc = s => String(s).replace(/[&<>"]/g, c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}[c]));

/* ---------- syntax colors ---------- */
// Each rule: a regex with one capture group per class, in order.
const RULES = {
  js: [/(\/\/[^\n]*|\/\*[\s\S]*?\*\/)|("(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`)|\b(const|let|var|function|async|await|return|if|else|try|catch|throw|new|for|of|in|while|import|from|export|default|true|false|null|undefined|typeof|this)\b|\b(\d+(?:\.\d+)?)\b|\b(artidir)\b/g, ["c", "s", "k", "n", "p"]],
  json: [/(\/\/[^\n]*)|("(?:\\.|[^"\\\n])*")(\s*:)?|\b(true|false|null)\b|(-?\b\d+(?:\.\d+)?(?:[eE][+-]?\d+)?\b)/g, ["c", "s", "_colon", "k", "n"]],
  bash: [/((?:^|\s)#[^\n]*)|("(?:\\.|[^"\\])*"|'[^']*')|\b(if|then|else|elif|fi|for|in|do|done|while|set|exit|export|case|esac|function|return|sleep)\b|(\$\{?[A-Za-z_][A-Za-z0-9_]*\}?|\$\(|\$\?)|\b(artidir|jq|printf|cat|curl|launchctl|date)\b/g, ["c", "s", "k", "n", "p"]],
  xml: [/(<!--[\s\S]*?-->)|(<\/?[A-Za-z][\w:.-]*|\/?>)|("(?:[^"])*")|\b([A-Za-z-]+)(?==)/g, ["c", "t", "s", "a"]]
};
function paint(lang, text) {
  if (lang === "jsonc") lang = "json";
  if (lang === "sh") lang = "bash";
  if (lang === "html") return paintHtml(text);
  if (lang === "console") return paintConsole(text);
  const rule = RULES[lang];
  if (!rule) return esc(text);
  const [rx, cls] = rule;
  rx.lastIndex = 0;
  let out = "", last = 0, m;
  while ((m = rx.exec(text))) {
    if (m[0] === "") { rx.lastIndex++; continue; }
    out += esc(text.slice(last, m.index));
    if (lang === "json" && m[2] !== undefined) {
      out += `<span class="${m[3] ? "hl-a" : "hl-s"}">${esc(m[2])}</span>` + (m[3] ? esc(m[3]) : "");
    } else {
      let i = 1; while (i < m.length && m[i] === undefined) i++;
      const c = cls[i - 1];
      out += c && c !== "_colon" ? `<span class="hl-${c}">${esc(m[0])}</span>` : esc(m[0]);
    }
    last = rx.lastIndex;
  }
  return out + esc(text.slice(last));
}
function paintHtml(text) {
  const rx = /(<script\b[^>]*>)([\s\S]*?)(<\/script>)|(<style\b[^>]*>)([\s\S]*?)(<\/style>)/g;
  let out = "", last = 0, m;
  while ((m = rx.exec(text))) {
    out += paint("xml", text.slice(last, m.index));
    if (m[1]) out += paint("xml", m[1]) + paint("js", m[2]) + paint("xml", m[3]);
    else out += paint("xml", m[4]) + paintCss(m[5]) + paint("xml", m[6]);
    last = rx.lastIndex;
  }
  return out + paint("xml", text.slice(last));
}
function paintCss(text) {
  const rx = /(\/\*[\s\S]*?\*\/)|("(?:[^"])*")|([a-z-]+)(?=\s*:[^:])|(#[0-9a-fA-F]{3,8}\b|\b\d+(?:\.\d+)?(?:px|rem|em|%|ch|s|ms)?\b)/g;
  let out = "", last = 0, m;
  while ((m = rx.exec(text))) {
    out += esc(text.slice(last, m.index));
    const c = m[1] ? "c" : m[2] ? "s" : m[3] ? "a" : "n";
    out += `<span class="hl-${c}">${esc(m[0])}</span>`;
    last = rx.lastIndex;
  }
  return out + esc(text.slice(last));
}
function paintConsole(text) {
  return text.split("\n").map(line => {
    if (line.startsWith("$ ")) return `<span class="pr">$ </span><span class="cmd">${paint("bash", line.slice(2))}</span>`;
    if (/^#/.test(line)) return `<span class="dim">${esc(line)}</span>`;
    if (/^artidir [a-z]+: /.test(line) || /^\s*(error)\s/.test(line)) return `<span class="err">${esc(line)}</span>`;
    if (/^\s*warning\s/.test(line)) return `<span class="hl-n">${esc(line)}</span>`;
    if (/^\s*advisory\s/.test(line)) return `<span class="dim">${esc(line)}</span>`;
    if (/^(sha256:|created |would create )/.test(line)) return `<span class="okc">${esc(line)}</span>`;
    return `<span class="out">${esc(line)}</span>`;
  }).join("\n");
}
function highlight(root = document) {
  $$("pre[data-lang]", root).forEach(pre => {
    const code = pre.querySelector("code") || pre;
    if (code.dataset.painted) return;
    code.innerHTML = paint(pre.dataset.lang, code.textContent);
    code.dataset.painted = "1";
  });
}

/* ---------- copy buttons ---------- */
function copyText(text, btn) {
  const done = () => { if (!btn) return; const t = btn.textContent; btn.textContent = "نُسخ"; btn.classList.add("done"); setTimeout(() => { btn.textContent = t; btn.classList.remove("done"); }, 1400); };
  if (navigator.clipboard && window.isSecureContext) navigator.clipboard.writeText(text).then(done, () => fallback());
  else fallback();
  function fallback() {
    const ta = document.createElement("textarea"); ta.value = text; ta.style.position = "fixed"; ta.style.opacity = "0";
    document.body.appendChild(ta); ta.select();
    try { document.execCommand("copy"); done(); } catch (e) { toast("تعذّر النسخ"); }
    ta.remove();
  }
}
function addCopy(root = document) {
  $$("figure.code", root).forEach(fig => {
    const cap = fig.querySelector("figcaption"), pre = fig.querySelector("pre");
    if (!cap || !pre || cap.querySelector(".copy")) return;
    const b = document.createElement("button");
    b.type = "button"; b.className = "copy"; b.textContent = "نسخ";
    b.addEventListener("click", () => {
      let text = pre.textContent;
      if (pre.dataset.lang === "console") {
        const cmds = text.split("\n").filter(l => l.startsWith("$ ")).map(l => l.slice(2));
        if (cmds.length) text = cmds.join("\n");
      }
      copyText(text.replace(/\n$/, ""), b);
    });
    cap.appendChild(b);
  });
}

/* ---------- toast ---------- */
let toastTimer;
function toast(msg) {
  let t = $(".toast");
  if (!t) { t = document.createElement("div"); t.className = "toast"; t.setAttribute("role", "status"); document.body.appendChild(t); }
  t.textContent = msg; t.hidden = false;
  clearTimeout(toastTimer); toastTimer = setTimeout(() => { t.hidden = true; }, 1800);
}

/* ---------- sentences to copy ---------- */
function addSay(root = document) {
  $$(".say", root).forEach(say => {
    const q = say.querySelector("q");
    if (!q || say.querySelector(".copy")) return;
    const b = document.createElement("button");
    b.type = "button"; b.className = "copy"; b.textContent = "نسخ";
    b.addEventListener("click", () => copyText(q.textContent, b));
    say.appendChild(b);
  });
}

/* ---------- the MCP configuration a reader copies ---------- */
// The page holds the configuration for the first choices in its markup;
// this writes it again as the choices change.
function initMcpGen() {
  const box = $("[data-mcp-gen]");
  if (!box) return;
  const f = name => $(`[data-g="${name}"]`, box);
  const draw = () => {
    const flags = f("mode").value === "flags";
    f("flags").hidden = !flags;
    const args = ["mcp", "--stdio"];
    if (flags) {
      const app = f("app").value.trim(), read = f("read").value.trim();
      if (read) args.push("--read", read);
      if (app) args.push("--app", app, "--allow-write", app);
      if (app && f("code").checked) args.push("--allow-code", app);
      if (f("create").checked) args.push("--allow-create-apps");
    }
    const command = f("path").checked ? "/Applications/artidir.app/Contents/MacOS/artidir" : "artidir";
    f("out").innerHTML = paint("json", JSON.stringify({ mcpServers: { artidir: { command, args } } }, null, 2));
  };
  box.addEventListener("input", draw);
  draw();
}

/* ---------- figures that show one panel at a time ---------- */
// The panels and their words are in the page's markup, and all show when no
// script runs. This shows one, and the buttons or the range that pick it;
// a range reads its panel's title out as its value.
function initSims() {
  $$("[data-sim]").forEach(fig => {
    const panels = $$(".sim-steps>li", fig), ctl = $(".sim-ctl", fig);
    if (panels.length < 2 || !ctl) return;
    const prev = $("[data-sim-prev]", fig), next = $("[data-sim-next]", fig);
    const range = $("[data-sim-range]", fig), at = $("[data-sim-at]", fig);
    const last = panels.length - 1;
    const show = i => {
      i = Math.max(0, Math.min(last, i));
      panels.forEach((p, j) => p.classList.toggle("off", j !== i));
      fig.dataset.on = String(i);
      // An end keeps its button in focus, so the button is marked, not disabled.
      if (prev) prev.setAttribute("aria-disabled", String(i === 0));
      if (next) next.setAttribute("aria-disabled", String(i === last));
      if (at) at.textContent = `${i + 1} / ${panels.length}`;
      if (range) {
        range.value = String(i);
        const title = $(".sim-cap b", panels[i]);
        if (title) range.setAttribute("aria-valuetext", title.textContent);
      }
    };
    if (prev) prev.addEventListener("click", () => show(Number(fig.dataset.on) - 1));
    if (next) next.addEventListener("click", () => show(Number(fig.dataset.on) + 1));
    if (range) {
      range.min = "0"; range.max = String(last); range.step = "1";
      range.addEventListener("input", () => show(Number(range.value)));
    }
    ctl.hidden = false;
    show(0);
  });
}

/* ---------- the pages before and after this one ---------- */
function addNext() {
  const pages = $$(".guide-n .pg"), at = pages.findIndex(a => a.hasAttribute("aria-current")), nav = document.createElement("nav");
  nav.className = "g-next"; nav.setAttribute("aria-label", "الصفحة السابقة والتالية");
  for (const [rel, word, page] of [["prev", "السابق", pages[at - 1]], ["next", "التالي", pages[at + 1]]]) {
    if (!page) continue;
    const a = document.createElement("a"), small = document.createElement("small");
    a.href = page.getAttribute("href"); a.rel = rel; small.textContent = word;
    a.append(small, page.textContent); nav.append(a);
  }
  $(".g-main").append(nav);
}

document.addEventListener("DOMContentLoaded", () => {
  highlight(); addCopy(); addSay(); initMcpGen(); initSims(); addNext();
  if (matchMedia("(max-width:1180px)").matches) $(".here details").open = false;
});
})();
