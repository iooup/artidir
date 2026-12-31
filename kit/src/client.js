// @artidir/client (spec/bridge.md §8): the guest-side client of the MCP Apps
// dialect plus the artidir extension. Hosts inject it into every guest as a
// classic script: this file is one function expression, which the host
// calls with its configuration, `{ host, bridge, limits }`
// (spec/rendering.md §2). It defines `window.artidir` and opens its session
// with the host on first use. Nothing here grants authority: the host checks
// every call against the app's contract.
(function (config) {
  "use strict";
  if (window.artidir) return;
  var parent = window.parent;
  var listen = window.addEventListener.bind(window);
  var limits = config.limits || {};
  var PROTOCOL = "2026-01-26";
  // The artidir extension's notifications (spec/bridge.md §5).
  var NOTE = "notifications/artidir/";
  var next = 0;
  var pending = {};
  // Requests sent and not answered, and those that wait for a place: the
  // desktop host refuses one past its budget (spec/bridge.md §1), which its
  // configuration names.
  var most = limits.BridgeInFlightMax;
  var open = 0;
  var line = [];
  var session = null;
  var state = null;
  var stateWaiters = [];
  var host = null;
  var context = {};
  // Whether this app's edits wait for the user (spec/mcp.md §2): its state
  // says so, or a save or remove was kept as a proposal.
  var proposes;
  var revisions = {};
  var chains = {};
  var handlers = { change: [], stale: [], teardown: [] };
  var folders = {};
  var waiters = [];
  var asked = 0;
  var dirty = false;

  function post(message) {
    message.jsonrpc = "2.0";
    parent.postMessage(message, "*");
  }

  function request(method, params, prefix) {
    var id = (prefix || "artidir-") + ++next;
    return new Promise(function (resolve, reject) {
      // As it is now, in JSON, and with U+FFFD for half a character, which
      // no file holds: the host answers nothing to what it cannot read, so
      // that would keep its place for good. What is no JSON rejects here.
      pending[id] = [resolve, reject, JSON.parse(JSON.stringify({ id: id, method: method, params: params }, function (key, value) {
        return value && value.toWellFormed ? value.toWellFormed() : value;
      }))];
      line.push(pending[id][2]);
      flow();
    });
  }

  function flow() {
    while (line.length && !(open >= most)) {
      open++;
      post(line.shift());
    }
  }

  function settle(id, failed, value) {
    var p = pending[id];
    delete pending[id];
    open--;
    p[failed](value);
    flow();
  }

  function feature(name) {
    var caps = (host && host.hostCapabilities) || {};
    return !!((caps.extensions || {})[name] || (caps.experimental || {})[name]);
  }

  // Whether the host implements the artidir feature `name`.
  function has(name) { return feature("artidir/" + name); }

  // Refuses here, before the host is asked, what the host does not give.
  function need(name) { if (!has(name)) throw { reason: "unsupported" }; }
  // Refuses here, before anything is asked, what no host would take.
  function refuse() { return Promise.reject({ reason: "invalid_params" }); }

  // Tells the host what the page shows, once connected and where the host
  // implements each feature `needs` names; the host answers nothing.
  function tell(method, params, needs) {
    connect().then(function () { if (needs.every(has)) post({ method: NOTE + method, params: params }); });
  }

  function applyContext(partial) {
    for (var key in partial) context[key] = partial[key];
    var root = document.documentElement;
    if (context.theme) root.dataset.theme = context.theme;
    var variables = (context.styles || {}).variables || {};
    for (var name in variables) root.style.setProperty(name, variables[name]);
  }

  // A change in a bound folder reaches that folder's handlers alone, one
  // in a list the user gave the app reaches that list's, one in a database
  // is the database layer's to hear, and one in the app's own data never
  // reaches any of them.
  function heard(kind, params) {
    if (params.database || params.catalog) return params.catalog == "waiting" && waiters.length && reread();
    var to = params.folder == null ? handlers : folders[params.folder] || {};
    (to[kind] || []).forEach(function (h) { h(params.file || params.dir, params); });
  }

  function listOf() {
    return connect().then(function () {
      need("waiting");
      return tool("arti_waiting", {});
    });
  }

  // One read for each change of the list, and only the newest one's
  // answer, or why it failed, reaches the handlers.
  function reread() {
    var n = ++asked;
    var to = function (list, e) { if (n == asked) waiters.forEach(function (h) { h(list, e); }); };
    listOf().then(to, function (e) { to(null, e); });
  }

  function setState(initial) {
    state = initial;
    proposes = proposes || initial.proposes;
    (initial.files || []).forEach(function (f) {
      if (!(f.file in revisions)) revisions[f.file] = f.revision;
    });
    stateWaiters.splice(0).forEach(function (w) { w(initial); });
    reporter.flush();
  }

  listen("message", function (event) {
    if (event.source !== parent) return;
    var m = event.data;
    if (!m || m.jsonrpc !== "2.0") return;
    if (pending[m.id]) {
      // The host frees a place a moment after it answers, so the next
      // request can come before that. It ran nothing: the same one again.
      if (most && m.error && m.error.code == -32020) return setTimeout(post, 20, pending[m.id][2]);
      return settle(m.id, m.error ? 1 : 0, m.error || m.result);
    }
    // Another client's session reaches every listener: the reporter uses it.
    if (m.result && m.result.protocolVersion && m.result.hostCapabilities) {
      reporter.seen = true;
      if (!host) host = m.result;
    }
    var params = m.params || {};
    if (m.method === "ui/notifications/tool-result") {
      var initial = params.structuredContent;
      if (initial && initial.app) setState(initial);
    } else if (m.method === "ui/notifications/host-context-changed") {
      applyContext(params);
    } else if (m.method === NOTE + "changed") {
      heard("change", params);
    } else if (m.method === NOTE + "stale") {
      heard("stale", params);
    } else if (m.method === "ui/resource-teardown" && m.id != null) {
      // The host is about to end the view: answer once every handler has
      // flushed what it holds; one that fails does not hold the others.
      var id = m.id;
      Promise.all(handlers.teardown.map(function (h) {
        return new Promise(function (resolve) { resolve(h()); }).catch(function () {});
      })).then(function () { post({ id: id, result: {} }); });
    }
  });

  function connect() {
    if (!session) {
      session = request("ui/initialize", {
        protocolVersion: PROTOCOL,
        appInfo: { name: "artidir-client", version: String(config.bridge || 2) },
        appCapabilities: {},
      }).then(function (result) {
        host = result;
        reporter.seen = true;
        applyContext(result.hostContext || {});
        post({ method: "ui/notifications/initialized", params: {} });
        return state || new Promise(function (resolve) { stateWaiters.push(resolve); });
      });
    }
    return session;
  }

  // A tool call under the app's own contract: rejects with the tool's
  // `{ reason, current? }` so a guest never mistakes an error for success.
  function tool(name, args) {
    return connect().then(function (initial) {
      args.app = initial.app;
      return request("tools/call", { name: name, arguments: args });
    }).then(function (result) {
      var out = (result && result.structuredContent) || {};
      if (result && result.isError) throw out;
      proposes = proposes || out.proposal;
      return out;
    }, function (error) {
      throw (error && error.data) || { reason: "internal", message: error && error.message };
    });
  }

  // The calls on files that `call` makes: the app's own, or those of a
  // folder the user chose, whose revisions `prefix` keeps apart, under
  // names no file has.
  function files(call, prefix) {
    function remember(file, out) {
      if (out.revision) revisions[prefix + file] = out.revision;
      return out;
    }

    // Saves and removes of one file run one after another, each on the
    // revision the last one left; an older result never replaces a newer
    // candidate.
    function serial(file, name, args, done) {
      var key = prefix + file;
      // The base is read once the session is open, when InitialState has
      // given each data file's revision.
      var run = function () {
        return connect().then(function () {
          args.file = file;
          args.baseRevision = revisions[key] || null;
          return call(name, args);
        }).then(done || function (out) { return remember(file, out); });
      };
      var chain = (chains[key] || Promise.resolve()).then(run, run);
      chains[key] = chain.catch(noop);
      return chain;
    }

    return {
      read: function (file, options) {
        var args = { file: file }, part = options && options.pointer != null;
        if (part) args.pointer = options.pointer;
        return call("arti_read", args).then(function (out) {
          return part ? out : remember(file, out);
        }, function (error) {
          // A pointer that names nothing says nothing of the file's absence.
          if (error.reason === "not_found" && !part) revisions[prefix + file] = null;
          throw error;
        });
      },
      readMany: function (query, cursor) {
        return call("arti_read_many", paged(prefix ? { files: query } : query, cursor)).then(function (out) {
          // A chosen folder's files, read together for a list or a search,
          // are not what the user edits: they give a save no base.
          prefix || (out.files || []).forEach(function (f) { remember(f.file, f); });
          return out;
        });
      },
      save: function (file, value) { return serial(file, "arti_save", { data: value }); },
      saveText: function (file, text) { return serial(file, "arti_save", { text: String(text) }); },
      remove: function (file) {
        return serial(file, "arti_delete", {}, function (out) {
          // A remove kept as a proposal (spec/mcp.md §2) leaves the file
          // there, at the base it had, as a save kept so does.
          if (!out.proposal) revisions[prefix + file] = null;
          return out;
        });
      },
    };
  }

  function paged(query, cursor) { return Object.assign({}, query, cursor && { cursor: cursor }); }

  function noop() {}

  // The first 32 hexadecimal digits of the SHA-256 (FIPS 180-4) of bytes.
  // A guest's frame has an opaque origin, where the browser's own digest may
  // be missing, and an answer's id must come out the same in every host
  // (spec/format.md §3.5, decision 47). The constants, the first 32 bits of the fractional parts
  // of the square and cube roots of the first primes, are computed on each
  // call.
  function sha256(bytes) {
    var k = [], h = [], m = [], l = bytes.length, n = 2, i = 0, j, a, w, out = "";
    function r(x, b) { return x >>> b | x << 32 - b; }
    for (; i < 64; n++) {
      for (j = 2; n % j; j++);
      if (j == n) {
        if (i < 8) h[i] = Math.sqrt(n) * 4294967296 | 0;
        k[i++] = Math.pow(n, 1 / 3) * 4294967296 | 0;
      }
    }
    // Big-endian words: the bytes, a one bit, zeros, and the length in bits.
    for (i = 0; i < l; i++) m[i >> 2] |= bytes[i] << 24 - i % 4 * 8;
    m[l >> 2] |= 128 << 24 - l % 4 * 8;
    m[(l + 8 >> 6 << 4) + 15] = l * 8;
    for (i = 0; i < m.length; i += 16) {
      for (a = h.slice(), w = [], j = 0; j < 64; j++) {
        var s = w[j - 15], t = w[j - 2], e = a[4], x = a[0],
          t1 = a[7] + (r(e, 6) ^ r(e, 11) ^ r(e, 25)) + (e & a[5] ^ ~e & a[6]) + k[j] +
            (w[j] = j < 16 ? m[i + j] | 0 : w[j - 16] + (r(s, 7) ^ r(s, 18) ^ s >>> 3) + w[j - 7] + (r(t, 17) ^ r(t, 19) ^ t >>> 10) | 0);
        a = [t1 + (r(x, 2) ^ r(x, 13) ^ r(x, 22)) + (x & a[1] ^ x & a[2] ^ a[1] & a[2]) | 0].concat(a);
        a[4] = a[4] + t1 | 0;
      }
      for (j = 0; j < 8; j++) h[j] = h[j] + a[j] | 0;
    }
    for (i = 0; i < 4; i++) out += (h[i] >>> 0).toString(16).padStart(8, "0");
    return out;
  }

  // The outbox the app's manifest names (spec/bridge.md §8, spec/format.md §3.5):
  // what the user asks of the app's agents, what became of each, and what
  // they wait for, as files the app already reads and writes. It saves
  // through arti_save as any save does, and adds no tool.
  var box = null;
  function outbox() {
    return box || (box = client.read("arti.json").then(function (manifest) {
      var c = manifest.content || {}, o = c.outbox;
      if (!o || typeof o.folder != "string") return null;
      var dir = "data/" + o.folder + "/";

      // The items a file holds, whatever its state.
      function list(content) { return content && Array.isArray(content.items) ? content.items.map(readable) : []; }
      // An item whose options hold an empty text, or one id twice, cannot
      // be read (spec/format.md §3.5): it is given without them, marked,
      // and takes no answer. Ids compare exactly.
      function readable(item) {
        var o = item && item.options, ids = {};
        if (!Array.isArray(o) || o.every(function (c) { var k = "#" + (c && c.id), was = ids[k]; ids[k] = 1; return c && c.text !== "" && !was; })) return item;
        item = Object.assign({}, item, { unreadable: true });
        delete item.options;
        delete item.multi;
        return item;
      }

      // Each of the two files, read whole: one read in flight, and at most
      // one more after it, which every call made meanwhile shares. Its items,
      // or none while it is absent, unnamed, or not its shape. A handler
      // hears them when it is added, and again when the file's revision is
      // not the one it last heard; one that throws is the page's error,
      // reported as one.
      function feed(name, then) {
        var file = name && "data/" + name, fns = [], queue = Promise.resolve(), due = null;
        function load() {
          if (!due) {
            var run = function () {
              due = null;
              return file ? client.read(file).catch(function (e) {
                if (e.reason != "not_found") throw e;
                return {};
              }) : {};
            };
            due = queue.then(run, run).then(function (got) {
              var items = got.state == "valid" ? list(got.content) : [], at = got.revision || "";
              if (then) then(items);
              fns.forEach(function (f) {
                if (f.at !== at) {
                  f.at = at;
                  setTimeout(f.fn, 0, items);
                }
              });
              return got;
            });
            queue = due.catch(noop);
          }
          return due;
        }
        // A first read that fails is tried once more a little later, so a
        // disk that was not there then still gives its first items.
        function first() {
          load().catch(function () { setTimeout(function () { load().catch(noop); }, 500); });
        }
        return { file: file, load: load, first: first, on: function (fn) { fns.push({ fn: fn }); first(); } };
      }

      // After each read of the receipts, each outbox file whose receipt is
      // settled is removed under its revision (spec/format.md §3.5): the one the
      // client holds, or, for files it holds none for, one read finds. One
      // call at a time, so pruning never fills the host's budget of calls
      // in flight. A file taken up is marked absent, and stays so once it is
      // removed, found gone, or refused, as an answer is to a view in an MCP
      // Apps host where only a window answers (spec/format.md §3.5); any
      // other failure forgets it, and the next read of the receipts looks
      // for it again. None is removed once a save or remove was kept as a
      // proposal.
      var pruning = Promise.resolve();
      function next(step) { pruning = pruning.then(step).catch(noop); }
      function forget(file) { delete revisions[file]; }
      function drop(file, revision) {
        revisions[file] = null;
        next(function () {
          return proposes || tool("arti_delete", { file: file, baseRevision: revision }).catch(function (e) {
            if (e.reason != "not_found" && e.reason != "forbidden") forget(file);
          });
        });
      }
      var receipts = feed(o.receipts, function (items) {
        var unknown = [], seen = new Set();
        items.forEach(function (r) {
          // Only a receipt the format allows, and the first for its id, which
          // is its current one.
          if (!r || typeof r.id != "string" || !/^[a-z0-9][a-z0-9-]{0,63}$/.test(r.id) || seen.has(r.id)) return;
          seen.add(r.id);
          var file = dir + r.id + ".json", revision = revisions[file];
          if (/^(done|failed|refused|expired|unknown)$/.test(r.status) && revision !== null) {
            revisions[file] = null;
            if (revision) drop(file, revision);
            else unknown.push(file);
          }
        });
        if (unknown.length) next(function () {
          return client.readMany({ files: unknown }).then(function (out) {
            unknown.forEach(forget);
            out.files.forEach(function (f) {
              if (f.revision) drop(f.file, f.revision);
              else if (f.error == "not_found") revisions[f.file] = null;
            });
          }, function () { unknown.forEach(forget); });
        });
      });
      var waiting = feed((c.waiting || {}).file);
      // A change to either file, or to a folder that holds it, while the
      // page is clean or dirty: the helper holds no input of the user's. A
      // change that names an outbox file, or a folder that holds it, makes
      // what is marked absent there worth looking for again. Changes are in
      // data/, where a file not named never is. It runs before the page's
      // own handlers, so none of them keeps it from hearing.
      function heard(path) {
        for (var file in revisions) {
          if (revisions[file] === null && !file.indexOf(dir) && !(file + "/").indexOf(path + "/")) forget(file);
        }
        [receipts, waiting].forEach(function (f) {
          if (!(f.file + "/").indexOf(path + "/")) f.load().catch(noop);
        });
      }
      handlers.change.unshift(heard);
      handlers.stale.unshift(heard);
      // Read once now, so a page that only asks still removes what is
      // settled where no change is ever heard.
      receipts.first();

      // Created once: never over a file that is there, whatever the client
      // holds for it. The envelope is the format's, first and unchanged.
      function create(id, kind, body, more) {
        var file = dir + id + ".json", envelope = Object.assign({ version: 1, id: id, at: new Date().toISOString(), kind: kind }, more);
        return tool("arti_save", { file: file, data: Object.assign({}, envelope, body, envelope), baseRevision: null }).then(function (out) {
          if (out.revision) revisions[file] = out.revision;
          return id;
        });
      }
      // What is not an object, or is a list, has no members to write.
      function bad(x) { return !x || typeof x != "object" || Array.isArray(x); }

      return {
        ask: function (kind, body) {
          return body != null && bad(body) ? refuse() :
            create(Date.now().toString(36) + "-" + Math.random().toString(36).slice(2, 8), kind, body);
        },
        // One item at one digest has one answer file, named by them, and
        // answered is read from the receipts' ids, whatever their state, as
        // well as from the file (spec/format.md §3.5). An item that says its kind is answered only
        // with the member that kind takes, as the core's call refuses
        // otherwise; `see` takes none.
        answer: function (item, value) {
          var member = { allow: "allow", choose: "choice", text: "text" }[item && item.kind];
          if (bad(item) || item.unreadable || typeof item.id != "string" || typeof item.digest != "string" || bad(value) ||
            item.kind != null && !(member in value)) return refuse();
          var id = "a-" + sha256(new TextEncoder().encode(item.id + "\0" + item.digest));
          return receipts.load().then(function (got) {
            return list(got.content).some(function (r) { return r && r.id == id; }) ? false :
              create(id, "answer", value, { item: item.id, digest: item.digest }).catch(function (e) {
                if (e.reason == "exists") return false;
                throw e;
              });
          });
        },
        onReceipts: receipts.on,
        onWaiting: waiting.on,
      };
    }, function (e) {
      // A standalone page reads only itself, and has no manifest.
      if (e.reason == "not_found" || e.reason == "forbidden") return null;
      box = null;
      throw e;
    }));
  }

  var queue = [], sent = [];
  var reporter = {
    seen: false,
    // In an MCP Apps host notifications are dropped: entries go through
    // `arti_log` once a session is open, and one is opened only when none
    // opened within ReporterConnectMs of load.
    flush: function () {
      if (!state || !(this.seen || session)) return;
      queue.splice(0).forEach(function (entry) {
        entry.app = state.app;
        request("tools/call", { name: "arti_log", arguments: entry }, "artidir-log-").catch(function () {});
      });
    },
  };

  function report(level, message, source, line) {
    var now = Date.now();
    sent = sent.filter(function (t) { return now - t < 60000; });
    if (sent.length >= (limits.DiagnosticsRateMax || 60)) return;
    sent.push(now);
    var entry = { level: level, message: String(message).slice(0, limits.DiagnosticMessageMaxBytes || 2048) };
    if (source) entry.source = String(source);
    if (line) entry.line = Number(line);
    if (config.host === "desktop") {
      post({ method: NOTE + "log", params: entry });
      return;
    }
    queue.push(entry);
    reporter.flush();
  }

  listen("error", function (e) {
    report("error", e.message || String(e.error), e.filename, e.lineno);
  });
  listen("unhandledrejection", function (e) {
    var reason = e.reason;
    report("error", "Unhandled rejection: " + ((reason && reason.message) || JSON.stringify(reason)));
  });
  listen("securitypolicyviolation", function (e) {
    report("warning", "Blocked by the content security policy: " + e.violatedDirective + " " + e.blockedURI);
  });
  // A call rejects with a plain object, which String makes "[object Object]".
  function said(value) {
    var text = String(value);
    try { return text === "[object Object]" ? JSON.stringify(value) : text; } catch (e) { return text; }
  }
  var consoleError = console.error;
  console.error = function () {
    report("error", [].map.call(arguments, said).join(" "));
    return consoleError.apply(console, arguments);
  };
  if (config.host !== "desktop") {
    setTimeout(function () {
      if (queue.length && !reporter.seen) connect();
    }, limits.ReporterConnectMs || 1500);
  }

  var client = {
    host: config.host,
    bridge: config.bridge,
    connect: connect,
    get state() { return state; },
    get theme() { return context.theme; },
    list: function (glob) { return tool("arti_list", glob ? { glob: glob } : {}); },
    // A folder the user bound to a request of the manifest
    // (spec/format.md §3.3): it reads there, and writes where the user let
    // the app. It shares nothing with the app's own files: its revisions
    // are kept apart, and its changes reach its own handlers.
    folder: function (name) {
      name = String(name);
      var own = folders[name] || (folders[name] = { change: [], stale: [] });
      // Refused here where the host binds no folder, and an open where it
      // opens no file there, so that no host answers with the app's own
      // file in its place.
      var call = function (toolName, args) {
        return connect().then(function () {
          need("folders");
          if (toolName === "arti_open") need("folder-open");
          args.folder = name;
          return tool(toolName, args);
        });
      };
      var is = function (what) {
        return connect().then(function (initial) {
          return has("folders") &&
            (initial.folders || []).some(function (f) { return f.name === name && f[what]; });
        });
      };
      return Object.assign(files(call, "\0" + name + "/"), {
        name: name,
        granted: function () { return is("granted"); },
        writable: function () { return is("writable"); },
        list: function (dir, cursor) { return call("arti_list", paged(dir && { dir: dir }, cursor)); },
        open: function (file) { return call("arti_open", { file: file }); },
        // Which file of the folder the app shows, or none: the desktop
        // app offers to edit it from its toolbar. It answers nothing, and
        // a host that offers no pencil is told nothing.
        show: function (file) {
          tell("showing", file == null ? {} : { folder: name, file: String(file) }, ["folders", "folder-edit"]);
        },
        onChange: function (h) { own.change.push(h); },
        onStale: function (h) { own.stale.push(h); },
      });
    },
    // A file of the app, or another artifact by its Ref: `{ ref }`.
    open: function (file) { return tool("arti_open", file && file.ref ? { ref: file.ref } : { file: file }); },
    // What waits for the user in every app (spec/bridge.md §4), where the
    // host gives the list and the user gave it to the app: refused here,
    // with `unsupported`, where the host gives none. `fn` hears the list
    // again after each change, or null and why it could not be read.
    waiting: function (fn) {
      if (fn) waiters.push(fn);
      return listOf();
    },
    // A request to the host of the manifest's key request `key`, sent with
    // the key the user bound to it (spec/bridge.md §4): the service's
    // answer, never the key. Only the request's method, path, headers, and
    // body go. Refused here, with `invalid_params`, for a key that is not a
    // name, before anything is asked, and with `unsupported` where the host
    // sends none.
    send: function (key, request) {
      if (typeof key != "string") return refuse();
      var r = request || {}, args = { key: key };
      ["method", "path", "headers", "body"].forEach(function (m) { var v = r[m]; if (v !== undefined) args[m] = v; });
      return connect().then(function () {
        need("send");
        return tool("arti_send", args);
      });
    },
    // A request of the MCP Apps dialect that has no method here, answered
    // with the host's own result or JSON-RPC error.
    request: function (method, params) { return connect().then(function () { return request(method, params); }); },
    openLink: function (url) { return client.request("ui/open-link", { url: String(url) }); },
    onChange: function (h) { handlers.change.push(h); },
    onStale: function (h) { handlers.stale.push(h); },
    onTeardown: function (h) { handlers.teardown.push(h); },
    setDirty: function (value) {
      value = !!value;
      if (value === dirty) return;
      dirty = value;
      tell("dirty", { dirty: dirty }, ["dirty"]);
    },
    // What the page offers the user to send to an app that takes text
    // (spec/bridge.md §5), or nothing: the window keeps the newest offer
    // and sends it only when the user asks. It answers nothing, and a
    // host that sends nothing is told nothing.
    offer: function (text) {
      tell("offer", text == null ? {} : { text: String(text) }, ["offer"]);
    },
    report: report,
    supports: feature,
    outbox: outbox,
  };
  Object.assign(client, files(tool, ""));
  Object.defineProperty(window, "artidir", { value: client });
})
