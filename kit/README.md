# kit

Guest-side libraries: `@artidir/client`, the dependency-free client both
hosts inject into every guest as `window.artidir`, implementing
[`spec/bridge.md`](../spec/bridge.md) over `postMessage`, and an optional
house style. Nothing here grants authority.

What an app's author needs — each member of `window.artidir`, the revision
and conflict rules, the outbox, the reporter, the module, and the house
style — is in
[`client.md`](client.md), from which `cargo xtask gen` writes the agent
skill's `references/client.md`. This file is for changing the kit.

## Files

| Path | What it is |
|---|---|
| `src/client.js` | The source: one function expression that a host calls with `{ host, bridge, limits }`. It defines `window.artidir`, and leaves one already there in place. |
| `dist/artidir-client.js` | The minified classic script. The core embeds it and places it in every guest, with the host kind and the limits written into it ([`spec/rendering.md` §2](../spec/rendering.md#2-host-injections)). |
| `dist/artidir-client.mjs` | The same client as an ES module, for an app built with a bundler from a copy of `kit/` ([`client.md` § As a module](client.md#as-a-module)). |
| `dist/artidir-storage.js` | The storage layer, from `src/storage.js`: `localStorage`, each key a file in the app's `data/storage/`, and `sessionStorage`, kept in memory. The core places it, after the client, into an entry that names either. |
| `dist/artidir-download.js` | The download layer, from `src/download.js`: a link with `download` hands what the page made to the host, which asks the user where to keep it. The core places it, after the client, into an entry that names `download`. |
| `dist/artidir-database.js` | The database layer, from `src/database.js`: `artidir.database(name)`, a handle on a database the manifest names. The core places it, after the client, into an entry that names `database`. |
| `tokens.css` | The 76 MCP Apps style variables, as fallbacks in a layer that any host value outranks ([`spec/rendering.md` §3](../spec/rendering.md#3-appearance-tokens)). |
| `style.css` | One house look on those tokens, which a guest may adopt. The core embeds both files for `artidir scaffold --style kit`. |
| `build.mjs` | Writes `dist/`. |
| `test/*.test.js` | The client, and the storage, download, and database layers, each against a scripted host. |

## Building and testing

`npm run build` writes the five files of `dist/`, which are committed, so
building artidir needs no Node.js. `npm test` runs the client and the layers
against a scripted host and checks that `dist/` is current, that the injected
script is one expression within 10.5 KB, and that `tokens.css` defines
exactly the 76 variables and `style.css` uses no other. `script/verify.sh`
runs it when Node.js is present. The kit
installs as [`docs/dependencies.md`](../docs/dependencies.md#kit-artidirclient-and-the-guest-host-page)
says: esbuild is its one dependency, for development only, and no
dependency runs a lifecycle script.

## Changing the client

- The injected script stays within 10.5 KB (10,752 bytes) minified, and
  backward compatible within bridge version 2: an app written against it
  keeps working
  ([decision 25](../docs/decisions.md#25-guest-client)).
- A new method is listed in `build.mjs`, so the module exports it by name.
- The client carries a SHA-256 of its own, because an answer's id must
  come out the same in every host and a guest's frame has an opaque
  origin ([`spec/bridge.md` §8](../spec/bridge.md#8-the-guest-client)).
  The tests check it against Node's own across the bounds of a block, and
  with the two vectors of
  [`spec/format.md` §3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits).
- A change an app's author can see is described in `client.md`; then
  `cargo xtask gen` writes the skill's reference again.
