// The download layer (spec/rendering.md §2 item 5) against a scripted host:
// a page's own bytes go to the host as `ui/download-file`, whichever way
// the page clicks its link, and an address is left to the browser. The real
// links and the real panel are level B's (B-029).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { build } from "../build.mjs";

const layer = readFileSync(new URL("../dist/artidir-download.js", import.meta.url), "utf8");
const tick = () => new Promise((resolve) => setTimeout(resolve, 5));

/** A page with the layer, over a client that records what it asks. */
function page({ supports = true, answer = async () => ({}) } = {}) {
  const asked = [], errors = [], native = [], listeners = [];
  class HTMLAnchorElement {
    constructor(href, download) { Object.assign(this, { href, download, isConnected: false }); }
    hasAttribute() { return this.download != null; }
    closest() { return this.hasAttribute() ? this : null; }
    click() { native.push(this.href); }
    dispatchEvent() { native.push(this.href); return true; }
  }
  class FileReader {
    readAsDataURL(blob) {
      blob.arrayBuffer().then((bytes) => {
        this.result = `data:${blob.type};base64,${Buffer.from(bytes).toString("base64")}`;
        this.onload();
      });
    }
  }
  let urls = 0;
  const URL = { createObjectURL: () => `blob:null/${++urls}`, revokeObjectURL() {} };
  const artidir = {
    connect: async () => ({}),
    supports: (feature) => supports && feature === "artidir/download",
    request: (method, params) => { asked.push([method, JSON.parse(JSON.stringify(params))]); return answer(); },
  };
  const window = { artidir, HTMLAnchorElement, addEventListener: (type, fn) => listeners.push(fn) };
  const context = vm.createContext({ window, URL, Blob, FileReader, atob, unescape, console: { error: (m) => errors.push(m) } });
  vm.runInContext(`(${layer.trim()})();`, context);
  const files = () => asked.map(([method, { contents: [{ type, resource }] }]) => {
    assert.deepEqual([method, type], ["ui/download-file", "resource"]);
    return [decodeURIComponent(resource.uri.slice("file:///".length)), resource.mimeType, Buffer.from(resource.blob, "base64").toString()];
  });
  /** A press on a link that is in the page. */
  const press = (link, defaultPrevented = false) => {
    const event = { target: link, defaultPrevented, preventDefault() { this.defaultPrevented = true; } };
    listeners.forEach((fn) => fn(event));
    return event.defaultPrevented;
  };
  return { link: (href, name) => new HTMLAnchorElement(href, name), press, URL, files, native, errors };
}

test("a link saves the bytes the page made, whichever way it is clicked", async () => {
  const p = page();
  const url = p.URL.createObjectURL(new Blob(["a,b"], { type: "text/csv" }));
  p.link(url, "تقرير.csv").click();
  // As pages do, the URL is let go right after the click.
  p.URL.revokeObjectURL(url);
  p.link("data:text/plain;charset=utf-8,caf%C3%A9", "x.txt").dispatchEvent({ type: "click" });
  assert.equal(p.press(p.link("data:;base64,aGk=", "")), true, "the browser does nothing more");
  await tick();
  assert.deepEqual(p.files(), [
    ["تقرير.csv", "text/csv", "a,b"],
    ["x.txt", "text/plain;charset=utf-8", "café"],
    ["download", "application/octet-stream", "hi"],
  ]);
  assert.deepEqual(p.native, []);
});

test("an address, a link that saves nothing, and a click the page stopped are left alone", async () => {
  const p = page();
  p.link("https://example.com/x.csv", "x.csv").click();
  p.link("data:,x").click();
  assert.equal(p.press(p.link("https://example.com/x.csv", "x.csv")), false);
  p.press(p.link("data:,x", "x.txt"), true);
  await tick();
  assert.deepEqual(p.files(), []);
  assert.deepEqual(p.native, ["https://example.com/x.csv", "data:,x"]);
});

test("a file the host does not save is said in the app's log", async () => {
  const none = page({ supports: false });
  none.link("data:,x", "x.txt").click();
  const large = page({ answer: async () => { throw { code: -32013, message: "too_large", data: { reason: "too_large" } }; } });
  large.link("data:,x", "x.txt").click();
  await tick();
  assert.deepEqual(none.files(), []);
  assert.deepEqual([...none.errors, ...large.errors], ["Not saved: x.txt (unsupported)", "Not saved: x.txt (too_large)"]);
});

test("dist/artidir-download.js is current and can sit inside a script element", async () => {
  const { download } = await build();
  assert.equal(layer, download, "run `npm run build` and commit dist/");
  assert.ok(download.startsWith("(function(") && download.trim().endsWith("})"));
  assert.ok(!download.includes("</script"));
});
