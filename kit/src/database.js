// The database layer (spec/rendering.md §2 item 6): `artidir.database(name)`,
// a handle on a database the app's manifest names (spec/format.md §3.11).
// Hosts inject it, after the client, into an entry that names `database`:
// this file is one function expression, which the host calls. It works
// through the client's public calls, and grants nothing: the core checks
// each query, and lets it only read.
(function () {
  "use strict";
  var client = window.artidir;
  var NOTE = "notifications/artidir/";
  // Each name's handlers, shared by every handle on it.
  var heard = Object.create(null);
  // One query at a time, in the order the page asked, over every handle.
  var line = Promise.resolve();

  // A change of a database names it and no file, so the client leaves it
  // to this listener.
  window.addEventListener("message", function (event) {
    var m = event.data;
    if (event.source !== window.parent || !m || !m.params) return;
    var own = heard[m.params.database];
    if (own) (own[m.method] || []).forEach(function (h) { h(m.params); });
  });

  function ask(name, sql, params) {
    return client.connect().then(function (initial) {
      if (!client.supports("artidir/databases")) throw { reason: "unsupported" };
      return client.request("tools/call", {
        name: "arti_query",
        arguments: { app: initial.app, database: name, sql: sql, params: params },
      }).then(function (result) {
        var out = (result && result.structuredContent) || {};
        if (result && result.isError) throw out;
        return out;
      }, function (error) {
        throw (error && error.data) || { reason: "internal", message: error && error.message };
      });
    });
  }

  client.database = function (name) {
    name = String(name);
    var own = heard[name] || (heard[name] = {});
    function on(kind) {
      return function (h) { (own[NOTE + kind] = own[NOTE + kind] || []).push(h); };
    }
    return {
      name: name,
      granted: function () {
        return client.connect().then(function (initial) {
          return client.supports("artidir/databases") &&
            (initial.databases || []).some(function (d) { return d.name === name && d.granted; });
        });
      },
      query: function (sql, params) {
        // As they are now, whatever the page does with its list meanwhile.
        params = [].concat(params == null ? [] : params);
        sql = String(sql);
        var asked = line.then(function () { return ask(name, sql, params); });
        line = asked.catch(function () {});
        return asked;
      },
      onChange: on("changed"),
      onStale: on("stale"),
    };
  };
})
