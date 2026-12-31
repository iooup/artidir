// Puts the reader's own device first, by what the browser calls itself. An
// iPad calls itself a Mac, and no Mac has a touch screen. Any other device,
// and a page without scripts, keep the order as it is written.
"use strict";

{
  const said = navigator.userAgent, apple = /Macintosh/.test(said);
  const os = /iPhone|iPad/.test(said) || (apple && navigator.maxTouchPoints > 1) ? "ios"
    : apple ? "mac" : /Linux/.test(said) && !/Android/.test(said) ? "linux" : null;
  const mine = document.querySelector(`.way[data-os="${os}"]`);
  if (mine) {
    mine.classList.add("mine");
    mine.querySelector(".this").hidden = false;
    mine.parentElement.prepend(mine);
  }
}
