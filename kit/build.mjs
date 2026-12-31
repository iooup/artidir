// Builds @artidir/client from src/client.js (decision 25):
//
// - dist/artidir-client.js: the classic script the hosts inject, minified, as
//   one function expression the host calls with its configuration. The
//   core embeds this file, so it is committed and kept current (a test
//   rebuilds it and compares).
// - dist/artidir-client.mjs: the ES module for apps built with a bundler. It
//   uses the injected client when a host provided one, so a view never
//   opens two sessions, and makes one only where no host did.
// - dist/artidir-storage.js: the storage layer, from src/storage.js
//   (decision 55), the classic script the hosts inject after the client into an
//   entry that names web storage, minified as the client is. The core embeds
//   it too.
// - dist/artidir-download.js: the download layer, from src/download.js, the
//   same way, into an entry that names `download`.
// - dist/artidir-database.js: the database layer, from src/database.js, the
//   same way, into an entry that names `database`.
import { transform } from "esbuild";
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";

const here = (path) => fileURLToPath(new URL(path, import.meta.url));

/** The function expression in `src/<name>.js`, minified. */
async function expression(name) {
  const source = readFileSync(here(`src/${name}.js`), "utf8").trim();
  // A bare function expression has no effect, so a minifier drops it: bind
  // it to a global, minify, and take the expression back.
  const { code } = await transform(`var __artidirclient=${source};`, {
    minify: true,
    loader: "js",
    target: "es2017",
  });
  const prefix = "var __artidirclient=";
  const trimmed = code.trim();
  if (!trimmed.startsWith(prefix) || !trimmed.endsWith(";")) {
    throw new Error("unexpected minifier output");
  }
  return trimmed.slice(prefix.length, -1);
}

/** The minified classic scripts and the module, as text. */
export async function build() {
  const script = await expression("client");
  const storage = await expression("storage");
  const download = await expression("download");
  const database = await expression("database");
  const names = [
    "connect", "read", "readMany", "save", "saveText", "remove", "list", "folder",
    "open", "openLink", "onChange", "onStale", "onTeardown", "setDirty", "report", "supports",
    "outbox", "waiting", "offer", "send", "request",
  ];
  const module =
    `const make=${script};\n` +
    `if(typeof window<"u"&&!window.artidir)make({host:"module",bridge:2,limits:{}});\n` +
    `const client=typeof window<"u"?window.artidir:void 0;\n` +
    `export default client;\n` +
    names.map((n) => `export const ${n}=(...a)=>client.${n}(...a);\n`).join("");
  return { script: `${script}\n`, module, storage: `${storage}\n`, download: `${download}\n`, database: `${database}\n` };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { script, module, storage, download, database } = await build();
  mkdirSync(here("dist"), { recursive: true });
  writeFileSync(here("dist/artidir-client.js"), script);
  writeFileSync(here("dist/artidir-client.mjs"), module);
  writeFileSync(here("dist/artidir-storage.js"), storage);
  writeFileSync(here("dist/artidir-download.js"), download);
  writeFileSync(here("dist/artidir-database.js"), database);
  console.log(`dist/artidir-client.js: ${Buffer.byteLength(script)} bytes`);
  console.log(`dist/artidir-storage.js: ${Buffer.byteLength(storage)} bytes`);
  console.log(`dist/artidir-download.js: ${Buffer.byteLength(download)} bytes`);
  console.log(`dist/artidir-database.js: ${Buffer.byteLength(database)} bytes`);
}
