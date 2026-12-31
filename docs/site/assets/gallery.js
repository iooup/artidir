// The gallery: the kinds and the words that pick from its apps.
"use strict";

// Arabic as it is typed: no marks, and one letter for its spellings.
const plain = text => text.toLowerCase().normalize("NFKD").replace(/[\u0300-\u036f\u064b-\u065f\u0670\u0640]/g, "").replace(/[أإآٱ]/g, "ا").replace(/ى/g, "ي").replace(/ة/g, "ه").replace(/\s+/g, " ").trim();

FIGS.gallery = el => {
  const find = $("input", el), none = $("[data-none]", el), cards = $$("[data-card]", el), picks = $$("[data-pick]", el);
  const words = new Map(cards.map(card => [card, plain(card.textContent + " " + card.dataset.keys)]));
  let kind = "";

  // A kind or words pick the apps, not both: choosing one clears the other.
  const draw = () => {
    const asked = plain(find.value).split(" ").filter(Boolean);
    for (const card of cards) card.hidden = !(asked.every(word => words.get(card).includes(word)) && (!kind || card.dataset.is.split(" ").includes(kind)));
    picks.forEach(b => b.setAttribute("aria-pressed", String(b.dataset.pick === kind)));
    none.hidden = cards.some(card => !card.hidden);
    none.textContent = none.hidden ? "" : `لا شيء باسم «${find.value.trim()}». جرّب كلمة أخرى، أو اطلبه من وكيلك.`;
  };
  picks.forEach(b => b.addEventListener("click", () => { kind = b.dataset.pick; find.value = ""; draw(); }));
  find.addEventListener("input", () => { kind = ""; draw(); });
  find.addEventListener("keydown", e => { if (e.key === "Escape" && find.value) { e.preventDefault(); find.value = ""; draw(); } });
  addEventListener("keydown", e => {
    if (e.key !== "/" || e.ctrlKey || e.metaKey || e.altKey || e.target.closest("input,textarea,select,[contenteditable]")) return;
    e.preventDefault(); find.focus();
  });
  draw();
};
