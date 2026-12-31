// The storage layer (decision 55, spec/rendering.md §2 item 4): `localStorage`
// and `sessionStorage` for a page in the guest frame, whose opaque origin
// gives it neither. Hosts inject it after the client, only into an entry
// that names either, as one function expression the host calls with its
// configuration, `{ files, read, page, truncated, limits }`: each key file of
// the app's data/storage/ as `{ file, text, revision, modified }`, whether
// the reader could read that folder at all, and whether the guest is a lone
// page, which has none. localStorage keeps each key as
// a file there (spec/format.md §3.7) and saves behind through the client;
// sessionStorage keeps its keys in memory. Nothing here grants authority:
// every save is a tool call the host checks.
(function (config) {
  "use strict";
  var client = window.artidir || null;
  var limits = config.limits || {};
  var MAX_BYTES = limits.StorageMaxBytes || 5242880;
  var MAX_KEYS = limits.StorageMaxKeys || 1000;
  var SEGMENT = limits.SegmentMaxBytes || 255;
  var DIR = "data/storage/";
  // Keys saved at once, so the page's own calls keep room in the host's
  // budget of calls in flight.
  var AT_ONCE = 4;
  // Whether saves reach the disk: a store the reader could read, of an app
  // that may write, until a save is refused for good.
  var persist = !!(client && config.read);
  var said = {};

  // Says `message` once through the client's reporter.
  function say(reason, message) {
    if (said[reason] || !client) return;
    said[reason] = true;
    client.report("warning", "localStorage: " + message);
  }

  // The UTF-8 length of a string, a lone surrogate as the three bytes of
  // the replacement character.
  function bytes(s) {
    for (var n = 0, i = 0; i < s.length; i++) {
      var c = s.charCodeAt(i);
      if (c < 128) n += 1;
      else if (c < 2048) n += 2;
      else if (c >> 10 == 54 && (s.charCodeAt(i + 1) >> 10) == 55) { n += 4; i++; }
      else n += 3;
    }
    return n;
  }

  // A key's file name, without its extension (spec/format.md §3.7): each
  // character of [a-z0-9_-], and `.` anywhere but first, as it is; every
  // other byte of its UTF-8 as `~` and two lowercase hex digits; the empty
  // key `~`. None for a key that is not well-formed Unicode.
  function encode(key) {
    if (key === "") return "~";
    for (var out = "", i = 0; i < key.length; i++) {
      var c = key.charAt(i), code = key.charCodeAt(i);
      if (/[a-z0-9_-]/.test(c) || (c == "." && i)) out += c;
      else if (code < 128) out += "~" + (code < 16 ? "0" : "") + code.toString(16);
      else {
        if (code >> 10 == 54) c = key.substr(i++, 2);
        try { out += encodeURIComponent(c).replace(/%/g, "~").toLowerCase(); } catch (e) { return null; }
      }
    }
    return out;
  }

  // The key a name stands for, or none when the name is not the one the
  // key would be given.
  function decode(stem) {
    if (!/^(?:[a-z0-9_.-]|~[0-9a-f]{2})+$|^~$/.test(stem)) return null;
    var key;
    try { key = stem == "~" ? "" : decodeURIComponent(stem.replace(/~/g, "%")); } catch (e) { return null; }
    return encode(key) === stem ? key : null;
  }

  // The key a file of data/storage/ holds, or none.
  function keyOf(file) {
    var m = /^data\/storage\/([^/]+)\.(json|txt)$/.exec(file);
    return m ? decode(m[1]) : null;
  }

  function isJson(text) {
    try { JSON.parse(text); return true; } catch (e) { return false; }
  }

  // The file a value of `key` is kept in, or none when its name would pass
  // the bound of one path segment.
  function fileOf(key, json) {
    var name = encode(key);
    if (name == null) return null;
    name += json ? ".json" : ".txt";
    return name.length <= SEGMENT ? DIR + name : null;
  }

  function full(message) {
    var error;
    try { error = new DOMException(message, "QuotaExceededError"); } catch (e) {
      error = new Error(message);
      error.name = "QuotaExceededError";
    }
    return error;
  }

  function arity(name, given, n) {
    if (given < n) throw new TypeError("Failed to execute '" + name + "' on 'Storage': " + n + " argument" + (n > 1 ? "s" : "") + " required, but only " + given + " present.");
  }

  // A store of keys and values, bounded as a browser's (spec/format.md §3.7).
  // `changed(key)` hears each key the page changed; `check(key)` refuses a
  // key the store cannot keep.
  function store(changed, check) {
    var items = new Map(), size = 0;
    function cost(key, value) { return value == null ? 0 : bytes(key) + bytes(value); }
    // Sets or removes a value, unbounded and unheard; gives the old one.
    function put(key, value) {
      var old = items.has(key) ? items.get(key) : null;
      size += cost(key, value) - cost(key, old);
      if (value == null) items.delete(key);
      else items.set(key, value);
      return old;
    }
    var api = {
      getItem: function (key) {
        arity("getItem", arguments.length, 1);
        key = String(key);
        return items.has(key) ? items.get(key) : null;
      },
      setItem: function (key, value) {
        arity("setItem", arguments.length, 2);
        key = String(key);
        value = String(value);
        var old = items.has(key) ? items.get(key) : null;
        if (old === value) return;
        var next = size + cost(key, value) - cost(key, old);
        if (old == null && items.size >= MAX_KEYS) throw full("The store holds " + MAX_KEYS + " keys.");
        if (next > MAX_BYTES && next > size) throw full("The store holds at most " + MAX_BYTES + " bytes.");
        if (check && !check(key)) throw full("The key is too long for a file name.");
        put(key, value);
        if (changed) changed(key);
      },
      removeItem: function (key) {
        arity("removeItem", arguments.length, 1);
        key = String(key);
        if (!items.has(key)) return;
        put(key, null);
        if (changed) changed(key);
      },
      clear: function () {
        Array.from(items.keys()).forEach(function (key) {
          put(key, null);
          if (changed) changed(key);
        });
      },
      key: function (n) {
        arity("key", arguments.length, 1);
        n = Number(n) >>> 0;
        var keys = Array.from(items.keys());
        return n < keys.length ? keys[n] : null;
      },
    };
    return {
      api: api,
      put: put,
      has: function (key) { return items.has(key); },
      peek: function (key) { return items.has(key) ? items.get(key) : null; },
      keys: function () { return Array.from(items.keys()); },
      length: function () { return items.size; },
    };
  }

  // The object a page sees: a browser's Storage, keys as named properties
  // that the prototype's names hide.
  function face(s) {
    var proto = typeof Storage == "function" ? Storage.prototype : Object.prototype;
    var target = Object.create(proto);
    var own = s.api;
    function named(t, name) { return typeof name == "string" && s.has(name) && !(name in t); }
    return new Proxy(target, {
      get: function (t, name, receiver) {
        if (typeof name == "string") {
          if (Object.prototype.hasOwnProperty.call(own, name)) return own[name];
          if (name == "length") return s.length();
          if (named(t, name)) return s.peek(name);
        }
        return Reflect.get(t, name, receiver);
      },
      set: function (t, name, value, receiver) {
        if (typeof name != "string") return Reflect.set(t, name, value, receiver);
        own.setItem(name, value);
        return true;
      },
      deleteProperty: function (t, name) {
        if (!named(t, name)) return Reflect.deleteProperty(t, name);
        own.removeItem(name);
        return true;
      },
      has: function (t, name) { return named(t, name) || name in t; },
      ownKeys: function (t) {
        return s.keys().filter(function (key) { return !(key in t); }).concat(Reflect.ownKeys(t));
      },
      getOwnPropertyDescriptor: function (t, name) {
        if (!named(t, name)) return Reflect.getOwnPropertyDescriptor(t, name);
        return { value: s.peek(name), writable: true, enumerable: true, configurable: true };
      },
      defineProperty: function (t, name, desc) {
        if (typeof name != "string" || !("value" in desc)) return Reflect.defineProperty(t, name, desc);
        own.setItem(name, desc.value);
        return true;
      },
    });
  }

  var local = store(schedule, function (key) { return fileOf(key, true) != null && fileOf(key, false) != null; });
  var session = store(null, null);
  var localFace = face(local);

  // What the layer knows of the disk: each key's file and its revision,
  // the other files of a key to remove at its next write, and each file's
  // revision.
  var disk = {};
  var extra = {};
  var known = {};
  // How many times the page changed each key, so a read never replaces a
  // newer value; and the keys due to save or saving.
  var gen = {};
  var due = {};
  var busy = {};
  var running = 0;
  var timer = null;
  var idle = [];

  // Of a key's two files, the one modified later wins, `.json` on a tie.
  (config.files || []).forEach(function (f) {
    var key = keyOf(f.file);
    if (key == null || typeof f.text != "string") return;
    known[f.file] = f.revision;
    var held = disk[key];
    if (held) {
      var wins = f.modified > held.modified || (f.modified == held.modified && /\.json$/.test(f.file));
      (extra[key] = extra[key] || []).push(wins ? held.file : f.file);
      if (!wins) return;
    }
    disk[key] = { file: f.file, modified: f.modified || 0, text: f.text };
  });
  Object.keys(disk).forEach(function (key) {
    local.put(key, disk[key].text);
    delete disk[key].text;
  });
  if (config.truncated) say("truncated", "data/storage/ holds more than the store's bound; the page was given part of it.");

  function pending(key) { return !!(due[key] || busy[key]); }

  // The client's dirty flag, shared with the page's own: set while either
  // holds what is not saved.
  var pageDirty = false, ours = false;
  if (client) {
    var setDirty = client.setDirty;
    client.setDirty = function (value) {
      pageDirty = !!value;
      setDirty.call(client, pageDirty || ours);
    };
    var dirty = function (value) {
      if (value === ours) return;
      ours = value;
      setDirty.call(client, pageDirty || ours);
    };
  }

  // Why the store keeps the page's values in memory alone.
  function stop(reason, message) {
    persist = false;
    due = {};
    say(reason, message);
    settle();
  }

  function schedule(key) {
    gen[key] = (gen[key] || 0) + 1;
    if (!persist) {
      say("memory", config.page ? "this page is not in an app's folder, so values last until it closes; make it an app to keep them." :
        "this store cannot save here; values last until the page closes.");
      return;
    }
    due[key] = true;
    dirty(true);
    if (!timer) timer = setTimeout(pump, 0);
  }

  // Starts the saves that are due, a few keys at a time.
  function pump() {
    timer = null;
    Object.keys(due).forEach(function (key) {
      if (running >= AT_ONCE || busy[key]) return;
      delete due[key];
      busy[key] = true;
      running++;
      save(key).catch(function (e) { lost(key, e); }).then(function () {
        delete busy[key];
        running--;
        pump();
      });
    });
    settle();
  }

  function settle() {
    if (running || Object.keys(due).length) return;
    if (client) dirty(false);
    idle.splice(0).forEach(function (resolve) { resolve(); });
  }

  // A save refused for good: the app cannot write, or this value cannot be
  // kept. Either way the page is not left dirty for it.
  function lost(key, e) {
    var reason = (e && e.reason) || "internal";
    if (reason == "forbidden") stop("forbidden", "saving is not allowed here; values last until the page closes.");
    else say("lost:" + key, "the value of " + JSON.stringify(key).slice(0, 80) + " was not saved (" + reason + ").");
  }

  function later(tries) {
    return new Promise(function (resolve) { setTimeout(resolve, Math.min(5000, 250 << tries)); });
  }

  // Whether `file` is there, its revision now held by the client.
  function refresh(file) {
    return client.read(file).then(function () { return true; }, function (e) {
      return !(e && e.reason == "not_found");
    });
  }

  // Runs `step` again while the host is busy or the disk unavailable, and
  // after reading the current revision when the page's value must win.
  function retry(file, step, tries) {
    return step().catch(function (e) {
      var reason = e && e.reason;
      if (reason == "busy" || reason == "unavailable") {
        return later(tries).then(function () { return retry(file, step, tries + 1); });
      }
      if (/^(conflict|exists|not_found|invalid_params)$/.test(reason) && tries < 3) {
        return refresh(file).then(function (there) {
          if (!there && step.removes) return {};
          return retry(file, step, tries + 1);
        });
      }
      throw e;
    });
  }

  function drop(file) {
    var step = function () { return client.remove(file); };
    step.removes = true;
    return retry(file, step, 0).then(function () { delete known[file]; });
  }

  function dropAll(files) {
    return files.reduce(function (done, file) {
      return done.then(function () { return drop(file); });
    }, Promise.resolve());
  }

  // Saves a key's latest value, or removes its files; then the files of
  // the key in another form.
  function save(key) {
    var value = local.peek(key), held = disk[key], others = extra[key] || [];
    delete extra[key];
    if (value == null) {
      delete disk[key];
      return dropAll((held ? [held.file] : []).concat(others));
    }
    var write = function (json) {
      var file = fileOf(key, json);
      return retry(file, function () { return client.saveText(file, value); }, 0).then(function (out) {
        known[file] = out.revision;
        disk[key] = { file: file };
        return dropAll(others.concat(held && held.file != file ? [held.file] : []).filter(function (f) { return f != file; }));
      });
    };
    var json = isJson(value);
    return write(json).catch(function (e) {
      // A value the page's JSON takes and the core's does not is text.
      if (json && e && e.reason == "invalid_json") return write(false);
      throw e;
    });
  }

  // A key's file changed on disk, to `text`: the store takes it, unless the
  // page changed the key since, and the page hears of it.
  function arrived(key, file, text, revision) {
    known[file] = revision;
    var held = disk[key], others = (extra[key] || []).filter(function (f) { return f != file; });
    if (held && held.file != file) others.push(held.file);
    if (others.length) extra[key] = others;
    else delete extra[key];
    disk[key] = { file: file };
    var old = local.put(key, text);
    if (old !== text) announce(key, old, text);
  }

  // A key's file is gone: the key goes with it, unless its other file is
  // there to read.
  function gone(key, file) {
    delete known[file];
    var others = (extra[key] || []).filter(function (f) { return f != file; });
    if (others.length) extra[key] = others;
    else delete extra[key];
    if (!disk[key] || disk[key].file != file) return;
    delete disk[key];
    if (others.length) return reread(others[0]);
    var old = local.put(key, null);
    if (old != null) announce(key, old, null);
  }

  // The text of a read's content.
  function textOf(out) {
    if (out.encoding == "json") return JSON.stringify(out.content);
    return out.encoding == "utf8" && typeof out.content == "string" ? out.content : null;
  }

  function reread(file) {
    var key = keyOf(file), at = gen[key] || 0;
    if (key == null || pending(key)) return Promise.resolve();
    return client.read(file).then(function (out) {
      var text = textOf(out);
      if (text != null && !pending(key) && (gen[key] || 0) == at) arrived(key, file, text, out.revision);
    }, function (e) {
      if (e && e.reason == "not_found" && !pending(key) && (gen[key] || 0) == at) gone(key, file);
    });
  }

  // Reads data/storage/ again: each key file whose revision is not the one
  // known, and each known one that is gone.
  function rescan() {
    var found = {}, present = {}, truncated = false, ats = {};
    Object.keys(disk).forEach(function (key) { ats[key] = gen[key] || 0; });
    function page(cursor) {
      return client.readMany({ glob: DIR + "*" }, cursor).then(function (out) {
        (out.files || []).forEach(function (f) {
          present[f.file] = true;
          if (f.revision) found[f.file] = f;
        });
        truncated = truncated || (out.truncated && !out.cursor);
        if (out.cursor) return page(out.cursor);
      });
    }
    return page().then(function () {
      var keys = {};
      Object.keys(found).forEach(function (file) {
        var key = keyOf(file);
        if (key == null) return;
        // Of two files of a key, the changed one wins, `.json` otherwise.
        var held = keys[key], fresh = known[file] !== found[file].revision;
        if (!held || (fresh && !held.fresh) || (fresh == held.fresh && /\.json$/.test(file))) keys[key] = { file: file, fresh: fresh };
      });
      Object.keys(keys).forEach(function (key) {
        var f = found[keys[key].file];
        Object.keys(found).forEach(function (file) {
          if (file != f.file && keyOf(file) === key && (extra[key] || []).indexOf(file) < 0) (extra[key] = extra[key] || []).push(file);
        });
        var text = textOf(f);
        if (keys[key].fresh && text != null && !pending(key)) arrived(key, f.file, text, f.revision);
      });
      if (truncated) return;
      Object.keys(disk).forEach(function (key) {
        if (!present[disk[key].file] && !pending(key) && (gen[key] || 0) == (ats[key] || 0)) gone(key, disk[key].file);
      });
    }).catch(function () {});
  }

  // A change the host announced in the app's own files (bridge §5).
  function heard(path) {
    if (keyOf(path) != null) return reread(path);
    if (path === "" || DIR.indexOf(path + "/") == 0) return rescan();
  }

  // The standard event of a change made elsewhere. The browser's
  // constructor takes only its own storage, so `storageArea` is set on the
  // event itself.
  function announce(key, oldValue, newValue) {
    var event, url = String(location.href);
    try {
      event = new StorageEvent("storage", { key: key, oldValue: oldValue, newValue: newValue, url: url });
    } catch (e) {
      event = new Event("storage");
      ["key", "oldValue", "newValue", "url"].forEach(function (name, i) {
        Object.defineProperty(event, name, { value: [key, oldValue, newValue, url][i], enumerable: true });
      });
    }
    try { Object.defineProperty(event, "storageArea", { value: localFace, enumerable: true }); } catch (e) {}
    window.dispatchEvent(event);
  }

  [["localStorage", localFace], ["sessionStorage", face(session)]].forEach(function (pair) {
    Object.defineProperty(window, pair[0], { value: pair[1], configurable: true, enumerable: true });
  });

  if (!client || !config.read) return;
  client.onChange(heard);
  client.onStale(heard);
  client.onTeardown(function () {
    if (timer) clearTimeout(timer);
    pump();
    return new Promise(function (resolve) {
      idle.push(resolve);
      settle();
    });
  });
  // The session opens now: InitialState says whether the app may write, and
  // which key files changed since the page was composed.
  client.connect().then(function (initial) {
    if (!initial.writable) stop("read-only", "this app is read-only; values last until it closes.");
    if (initial.truncated) return rescan();
    var listed = {};
    (initial.files || []).forEach(function (f) {
      if (keyOf(f.file) == null) return;
      listed[f.file] = true;
      if (known[f.file] !== f.revision) reread(f.file);
    });
    Object.keys(known).forEach(function (file) {
      var key = keyOf(file);
      if (!listed[file] && !pending(key)) gone(key, file);
    });
  }).catch(function () {});
})
