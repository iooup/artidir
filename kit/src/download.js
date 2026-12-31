// The download layer (spec/rendering.md §2 item 5): a link with `download`
// saves what the page made. A guest's frame may not download, so the layer
// hands the bytes to the host, which asks the user where to keep them.
// Hosts inject it, after the client, into an entry that names `download`:
// this file is one function expression, which the host calls. An address
// is not the page's own bytes: such a link is left as it was, and refused.
(function () {
  "use strict";
  var client = window.artidir;
  var anchor = window.HTMLAnchorElement.prototype;
  var click = anchor.click, dispatch = anchor.dispatchEvent;
  var create = URL.createObjectURL, revoke = URL.revokeObjectURL;
  // The page's policy lets nothing read a `blob:` URL back, so each one's
  // blob is kept while its URL stands.
  var blobs = {};
  URL.createObjectURL = function (blob) {
    var url = create.call(URL, blob);
    if (blob instanceof Blob) blobs[url] = blob;
    return url;
  };
  URL.revokeObjectURL = function (url) {
    delete blobs[url];
    revoke.call(URL, url);
  };

  function made(url) {
    if (blobs[url]) return blobs[url];
    var m = /^data:([^,]*?)(;\s*base64)?,([^]*)$/i.exec(url);
    if (!m) return null;
    // Each `%XX` is a byte, and the browser wrote every other character as
    // such or in ASCII.
    var text = unescape(m[3]);
    if (m[2]) text = atob(text);
    return new Blob([Uint8Array.from(text, function (c) { return c.charCodeAt(0); })], { type: m[1] });
  }

  // Whether `link` saves what the page made; the host is then asked.
  function save(link) {
    var blob = link.hasAttribute("download") && made(link.href);
    if (!blob) return false;
    var name = link.download || "download";
    client.connect().then(function () {
      if (!client.supports("artidir/download")) throw { reason: "unsupported" };
      return new Promise(function (resolve, reject) {
        var reader = new FileReader();
        reader.onload = function () { resolve(reader.result); };
        reader.onerror = function () { reject(reader.error); };
        reader.readAsDataURL(blob);
      });
    }).then(function (url) {
      return client.request("ui/download-file", { contents: [{ type: "resource", resource: {
        uri: "file:///" + encodeURIComponent(name),
        mimeType: blob.type || "application/octet-stream",
        blob: url.slice(url.indexOf(",") + 1),
      } }] });
    }).catch(function (e) {
      console.error("Not saved: " + name + " (" + ((e.data || e).reason || e.message) + ")");
    });
    return true;
  }

  // A link in the page: after the page's own handlers, which may stop it.
  window.addEventListener("click", function (event) {
    var link = event.target.closest && event.target.closest("a[download]");
    if (link && !event.defaultPrevented && save(link)) event.preventDefault();
  });
  // One made for a press and never put in the page, whose click reaches no
  // listener here.
  anchor.click = function () {
    if (this.isConnected || !save(this)) click.call(this);
  };
  anchor.dispatchEvent = function (event) {
    return event.type == "click" && !this.isConnected && save(this) || dispatch.call(this, event);
  };
})
