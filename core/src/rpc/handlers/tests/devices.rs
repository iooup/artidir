//! The shell's devices (decision 40): `devices.get`, `devices.add`,
//! `devices.renew`, and `devices.set` over `devices.json`, which never show
//! or take a digest.

use super::*;

fn file(h: &Harness) -> Value {
    serde_json::from_str(&h.s.text("state/devices.json").expect("the file")).unwrap()
}

#[test]
fn devices_get_shows_no_device_and_the_listener_off_while_the_file_is_absent() {
    let h = Harness::new();
    let got = h.ok("devices.get", json!({}));
    assert_eq!(
        got,
        json!({"devices": {"version": 1, "on": false, "devices": []}})
    );
    h.s.file("state/devices.json", "{ broken");
    let broken = h.ok("devices.get", json!({}));
    assert_eq!(broken["devices"]["devices"], json!([]));
    assert_eq!(
        broken["revision"],
        revision_of("{ broken"),
        "its revision, so devices.set can replace it"
    );
}

/// A link without the listener's key would have the device trust whatever
/// answers, so a key that cannot be read makes no device and no secret.
#[test]
fn a_device_comes_with_the_listener_s_key_or_not_at_all() {
    let key = "c0de".repeat(16);
    let given = key.clone();
    let h = Harness::new();
    let h = Harness {
        d: h.d.with_listener_key(move || Ok(given.clone())),
        s: h.s,
    };
    let added = h.ok("devices.add", json!({"name": "Phone"}));
    assert_eq!(added["key"], key.as_str());
    let renewed = h.ok("devices.renew", json!({"id": added["id"]}));
    assert_eq!(renewed["key"], key.as_str());
    let before = h.s.text("state/devices.json");
    let h = Harness {
        d: h.d
            .with_listener_key(|| Err("not its owner's alone".into())),
        s: h.s,
    };
    assert_eq!(
        h.fails("devices.add", json!({"name": "Tablet"})).0,
        "internal"
    );
    assert_eq!(
        h.fails("devices.renew", json!({"id": added["id"]})).0,
        "internal"
    );
    assert_eq!(h.s.text("state/devices.json"), before, "nothing changed");
}

#[test]
fn devices_add_returns_the_secret_once_and_keeps_only_its_digest() {
    let h = Harness::new();
    let added = h.ok("devices.add", json!({"name": "  Kitchen phone "}));
    let id = added["id"].as_str().unwrap().to_owned();
    let secret = added["secret"].as_str().unwrap().to_owned();
    assert!(
        id.len() == 18 && id.starts_with("d-"),
        "an id the core made: {id}"
    );
    assert!(
        secret.len() == 64
            && secret
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "64 lowercase hex digits"
    );
    assert_eq!(
        added["devices"],
        json!({"version": 1, "on": false, "devices": [{"id": id, "name": "Kitchen phone"}]})
    );
    let kept = file(&h);
    let text = kept.to_string();
    assert!(!text.contains(&secret), "never the secret: {text}");
    assert_eq!(
        kept["devices"][0]["secret"],
        crate::rpc::secret_digest(&secret),
        "its digest"
    );
    let got = h.ok("devices.get", json!({}));
    assert!(
        !got.to_string()
            .contains(kept["devices"][0]["secret"].as_str().unwrap()),
        "no digest shown: {got}"
    );
    assert_eq!(got["revision"], added["revision"]);
    let settings = h.d.device_settings(&Ctx::background());
    assert!(
        settings.authenticate(&secret).is_none(),
        "off until the user turns the listener on"
    );
    let other = h.ok("devices.add", json!({"name": "Tablet"}));
    assert_ne!(other["id"], added["id"]);
    assert_ne!(other["secret"], added["secret"]);
}

#[test]
fn devices_add_refuses_a_bad_name_a_device_past_devices_max_and_a_broken_file() {
    let h = Harness::new();
    for name in ["", "   ", "a\u{202e}b", "tab\there", &"x".repeat(65)] {
        let (why, data) = h.fails("devices.add", json!({"name": name}));
        assert_eq!(why, "invalid_params", "{name:?}: {data}");
    }
    assert!(!h.s.exists("state/devices.json"), "nothing written");
    for n in 0..crate::limits::as_usize::DEVICES_MAX {
        h.ok("devices.add", json!({"name": format!("Device {n}")}));
    }
    let before = h.s.text("state/devices.json");
    let (why, _) = h.fails("devices.add", json!({"name": "One more"}));
    assert_eq!(why, "too_large");
    assert_eq!(h.s.text("state/devices.json"), before);
    h.s.file("state/devices.json", "{ broken");
    let (why, _) = h.fails("devices.add", json!({"name": "Phone"}));
    assert_eq!(why, "unsupported");
    assert_eq!(
        h.s.text("state/devices.json").as_deref(),
        Some("{ broken"),
        "left as it is"
    );
}

/// A new pairing code for a device the user keeps: a new secret, returned
/// this once, its digest in place of the old one, so the old secret is no
/// one; its id, name, apps, and documents as they were, and every other
/// device untouched.
#[test]
fn devices_renew_gives_a_device_a_new_secret_and_keeps_the_rest() {
    let h = Harness::new();
    let phone = h.ok("devices.add", json!({"name": "Phone"}));
    let tablet = h.ok("devices.add", json!({"name": "Tablet"}));
    let id = phone["id"].as_str().unwrap().to_owned();
    let old = phone["secret"].as_str().unwrap().to_owned();
    let set = h.ok(
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "port": 7790, "devices": [
            {"id": id, "name": "Phone", "apps": ["main:apps/tasks"], "documents": true},
            {"id": tablet["id"], "name": "Tablet"}
        ]}, "baseRevision": tablet["revision"]}),
    );
    let tablet_digest = file(&h)["devices"][1]["secret"].clone();

    let renewed = h.ok("devices.renew", json!({"id": id}));
    let secret = renewed["secret"].as_str().unwrap().to_owned();
    assert_eq!(renewed["id"], json!(id));
    assert!(
        secret.len() == 64
            && secret
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && secret != old,
        "a new secret of 64 lowercase hex digits"
    );
    assert_eq!(
        renewed["devices"], set["devices"],
        "its id, name, apps, and documents, and the tablet, as they were"
    );
    assert_ne!(renewed["revision"], set["revision"]);
    let kept = file(&h);
    assert!(!kept.to_string().contains(&secret), "never the secret");
    assert_eq!(
        kept["devices"][0]["secret"],
        crate::rpc::secret_digest(&secret)
    );
    assert_eq!(
        kept["devices"][1]["secret"], tablet_digest,
        "the tablet's digest as it was"
    );
    let settings = h.d.device_settings(&Ctx::background());
    assert!(
        settings.authenticate(&secret).is_some(),
        "the new secret is the device"
    );
    assert!(
        settings.authenticate(&old).is_none(),
        "the old one is no one"
    );
    assert!(
        settings
            .authenticate(tablet["secret"].as_str().unwrap())
            .is_some()
    );
}

#[test]
fn devices_renew_refuses_an_id_the_file_does_not_hold_and_a_broken_file() {
    let h = Harness::new();
    let (why, data) = h.fails("devices.renew", json!({"id": "d-0000000000000000"}));
    assert_eq!(why, "invalid_params", "{data}");
    assert_eq!(data["pointer"], "/id", "{data}");
    assert!(!h.s.exists("state/devices.json"), "nothing written");
    h.ok("devices.add", json!({"name": "Phone"}));
    let before = h.s.text("state/devices.json");
    let (why, _) = h.fails("devices.renew", json!({"id": "d-0000000000000000"}));
    assert_eq!(why, "invalid_params");
    assert_eq!(h.s.text("state/devices.json"), before, "nothing written");
    h.s.file("state/devices.json", "{ broken");
    let (why, _) = h.fails("devices.renew", json!({"id": "d-0000000000000000"}));
    assert_eq!(why, "unsupported");
    assert_eq!(
        h.s.text("state/devices.json").as_deref(),
        Some("{ broken"),
        "left as it is"
    );
}

#[test]
fn devices_set_changes_devices_by_id_and_keeps_each_digest() {
    let h = Harness::new();
    let phone = h.ok("devices.add", json!({"name": "Phone"}));
    let tablet = h.ok("devices.add", json!({"name": "Tablet"}));
    let digests = file(&h)["devices"].clone();
    let (phone_id, tablet_id) = (phone["id"].clone(), tablet["id"].clone());
    let set = h.ok(
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "port": 7790, "devices": [
            {"id": phone_id, "name": "Kitchen phone", "apps": ["main:apps/tasks", "main:apps/tasks"], "documents": true}
        ]}, "baseRevision": tablet["revision"]}),
    );
    assert_eq!(
        set["devices"],
        json!({"version": 1, "on": true, "port": 7790, "devices": [
            {"id": phone_id, "name": "Kitchen phone", "apps": ["main:apps/tasks"], "documents": true}
        ]}),
        "renamed, given an app once and documents; the tablet removed"
    );
    let kept = file(&h);
    assert_eq!(
        kept["devices"][0]["secret"], digests[0]["secret"],
        "the digest as it was"
    );
    let settings = h.d.device_settings(&Ctx::background());
    assert!(
        settings
            .authenticate(phone["secret"].as_str().unwrap())
            .is_some()
    );
    assert!(
        settings
            .authenticate(tablet["secret"].as_str().unwrap())
            .is_none(),
        "the removed device is no one"
    );
    let stale = h.fails(
        "devices.set",
        json!({"devices": {"version": 1, "on": false, "devices": []}, "baseRevision": tablet["revision"]}),
    );
    assert_eq!(stale.0, "conflict");
    for (devices, at) in [
        (
            json!([{"id": tablet_id, "name": "Tablet"}]),
            "/devices/devices/0/id",
        ),
        (
            json!([{"id": "d-0000000000000000", "name": "New"}]),
            "/devices/devices/0/id",
        ),
        (
            json!([{"id": phone_id, "name": "A"}, {"id": phone_id, "name": "B"}]),
            "/devices/devices/1/id",
        ),
        (
            json!([{"id": phone_id, "name": " "}]),
            "/devices/devices/0/name",
        ),
        (
            json!([{"id": phone_id, "name": "P", "apps": ["gone:apps/x"]}]),
            "/devices/devices/0/apps/0",
        ),
    ] {
        let (why, data) = h.fails(
            "devices.set",
            json!({"devices": {"version": 1, "on": true, "devices": devices}, "baseRevision": set["revision"]}),
        );
        assert_eq!(why, "invalid_params", "{devices}: {data}");
        assert_eq!(data["pointer"], at, "{devices}: {data}");
    }
    let (why, _) = h.fails(
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "port": 80, "devices": []}, "baseRevision": set["revision"]}),
    );
    assert_eq!(why, "invalid_params", "a port below 1024");
    assert_eq!(file(&h), kept, "nothing refused was written");
}

#[test]
fn only_the_shell_manages_devices() {
    let h = Harness::with(apps);
    let guest = open_guest(&h, "main:apps/tasks").0;
    for method in ["devices.get", "devices.add", "devices.renew", "devices.set"] {
        let (why, _) = h.as_(&guest, method, json!({})).expect_err(method);
        assert_eq!(why, "forbidden", "{method}");
    }
}

/// How devices reach this Mac — the name or address they use for it, and
/// the port the carrier forwards — is kept for the pairing link and read
/// for nothing else: set, shown, kept by every other change, and checked
/// as the file's other fields are (`spec/refs-and-storage.md` §6).
#[test]
fn how_devices_reach_this_mac_is_kept_for_the_pairing_link() {
    let h = Harness::new();
    let added = h.ok("devices.add", json!({"name": "Phone"}));
    let id = added["id"].as_str().unwrap().to_owned();
    assert!(file(&h).get("reach").is_none(), "no key while none is set");
    let mut devices = added["devices"].clone();
    devices["reach"] = json!({"host": "my-mac.example.ts.net", "port": 443});
    let set = h.ok(
        "devices.set",
        json!({"devices": devices, "baseRevision": added["revision"]}),
    );
    let reach = json!({"host": "my-mac.example.ts.net", "port": 443});
    assert_eq!(set["devices"]["reach"], reach);
    assert_eq!(h.ok("devices.get", json!({}))["devices"]["reach"], reach);
    assert_eq!(file(&h)["reach"], reach);
    let second = h.ok("devices.add", json!({"name": "Tablet"}));
    assert_eq!(second["devices"]["reach"], reach, "adding keeps it");
    for host in ["fd7a:115c:a1e0::1", "100.64.0.1", "mac"] {
        let mut devices = h.ok("devices.get", json!({}))["devices"].clone();
        devices["reach"] = json!({"host": host});
        let revision = h.ok("devices.get", json!({}))["revision"].clone();
        let set = h.ok(
            "devices.set",
            json!({"devices": devices, "baseRevision": revision}),
        );
        assert_eq!(set["devices"]["reach"], json!({"host": host}), "{host}");
    }
    let before = h.s.text("state/devices.json").unwrap();
    for (reach, at) in [
        (json!({"host": ""}), "/devices/reach/host"),
        (json!({"host": "my mac"}), "/devices/reach/host"),
        (json!({"host": "[fd7a::1]"}), "/devices/reach/host"),
        (json!({"host": "mac\u{202e}"}), "/devices/reach/host"),
        (json!({"host": "a".repeat(254)}), "/devices/reach/host"),
        (json!({"host": "mac", "port": 0}), "/devices/reach/port"),
        (json!({"host": "mac", "port": 65536}), "/devices/reach/port"),
    ] {
        let mut devices = h.ok("devices.get", json!({}))["devices"].clone();
        devices["reach"] = reach.clone();
        let revision = h.ok("devices.get", json!({}))["revision"].clone();
        let (why, data) = h.fails(
            "devices.set",
            json!({"devices": devices, "baseRevision": revision}),
        );
        assert_eq!(why, "invalid_params", "{reach}: {data}");
        assert_eq!(data["pointer"], at, "{reach}");
        assert_eq!(h.s.text("state/devices.json").unwrap(), before, "{reach}");
    }
    let mut devices = h.ok("devices.get", json!({}))["devices"].clone();
    devices.as_object_mut().unwrap().remove("reach");
    let revision = h.ok("devices.get", json!({}))["revision"].clone();
    h.ok(
        "devices.set",
        json!({"devices": devices, "baseRevision": revision}),
    );
    assert!(file(&h).get("reach").is_none(), "taken away");
    let mut broken = file(&h);
    broken["reach"] = json!({"host": "my mac"});
    h.s.file("state/devices.json", &broken.to_string());
    assert!(
        h.ok("devices.get", json!({}))["devices"]["devices"]
            .as_array()
            .unwrap()
            .is_empty(),
        "a file that breaks a rule is read as none, and authenticates no one: {id}"
    );
}

/// A dispatcher over machine state with the folder `disk` mounted, and a
/// device added: its id and the file's revision.
fn with_disk(s: &Scratch) -> (Dispatcher, String, Value) {
    s.file("root/a.md", "main");
    s.file("disk/far.md", "far\n");
    let d = machine(s);
    let mounted = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    assert_eq!(mounted["result"]["source"]["id"], "disk", "{mounted}");
    let added = shell_call(&d, "devices.add", json!({"name": "Phone"}));
    let id = added["result"]["id"].as_str().expect("an id").to_owned();
    (d, id, added["result"]["revision"].clone())
}

/// `devices.set` with the device `id` given `sources`.
fn give(d: &Dispatcher, id: &str, revision: &Value, sources: Value) -> Value {
    shell_call(
        d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [
            {"id": id, "name": "Phone", "sources": sources}
        ]}, "baseRevision": revision}),
    )
}

fn kept(s: &Scratch) -> Value {
    serde_json::from_str(&s.text("state/devices.json").expect("the file")).unwrap()
}

/// A new pairing code keeps the folders the device was given, as it keeps
/// its name and what it may change.
#[test]
fn devices_renew_keeps_the_folders_a_device_was_given() {
    let s = Scratch::new();
    let (d, id, revision) = with_disk(&s);
    let given = give(&d, &id, &revision, json!(["disk"]));
    assert!(given["result"]["revision"].is_string(), "{given}");
    let old = kept(&s)["devices"][0]["secret"].clone();
    let renewed = shell_call(&d, "devices.renew", json!({"id": id}));
    assert_eq!(
        renewed["result"]["devices"]["devices"][0]["sources"],
        json!(["disk"]),
        "{renewed}"
    );
    let file = kept(&s);
    assert_eq!(file["devices"][0]["sources"], json!(["disk"]));
    assert_ne!(file["devices"][0]["secret"], old, "a new secret");
}

/// `devices.set` gives a device a mounted source to read (decision 40),
/// and refuses `main`, which it reads always, and
/// an id that names no mounted source now: a folder mounted later under
/// it would be the device's without the user giving it.
#[test]
fn devices_set_gives_a_device_only_a_folder_mounted_now() {
    let s = Scratch::new();
    let (d, id, revision) = with_disk(&s);
    assert!(
        kept(&s)["devices"][0].get("sources").is_none(),
        "not named while it gives none, so an earlier version still reads the file"
    );
    for (sources, why) in [
        (json!(["main"]), "the workspace"),
        (json!(["gone"]), "no source"),
        (json!(["disk", "gone"]), "one of them no source"),
    ] {
        let refused = give(&d, &id, &revision, sources);
        assert_eq!(
            refused["error"]["data"]["reason"], "invalid_params",
            "{why}: {refused}"
        );
        assert!(
            refused["error"]["data"]["pointer"]
                .as_str()
                .is_some_and(|p| p.starts_with("/devices/devices/0/sources/")),
            "{why}: {refused}"
        );
    }
    assert!(kept(&s)["devices"][0].get("sources").is_none());
    let given = give(&d, &id, &revision, json!(["disk", "disk"]));
    assert_eq!(
        given["result"]["devices"]["devices"][0]["sources"],
        json!(["disk"]),
        "once: {given}"
    );
    assert_eq!(kept(&s)["devices"][0]["sources"], json!(["disk"]));
    let settings = d.device_settings(&Ctx::background());
    assert_eq!(settings.devices[0].sources, ["disk"]);
    let taken = give(&d, &id, &given["result"]["revision"], json!([]));
    assert!(
        taken["result"]["devices"]["devices"][0]
            .get("sources")
            .is_none(),
        "{taken}"
    );
    assert!(kept(&s)["devices"][0].get("sources").is_none());
}

/// `devices.set` with the device `id` given `sources` to read and, of
/// them, `documents` to write documents in.
fn give_documents(
    d: &Dispatcher,
    id: &str,
    revision: &Value,
    sources: Value,
    documents: Value,
) -> Value {
    shell_call(
        d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [
            {"id": id, "name": "Phone", "sources": sources, "documentSources": documents}
        ]}, "baseRevision": revision}),
    )
}

/// `devices.set` gives a device documents in a folder it is given to read
/// (decision 40), and refuses one it is not given to
/// read in the same call, so a folder taken from a device takes its
/// documents with it; and a folder that holds the workspace or lies in
/// it, whose documents are the workspace's. No mount makes such a folder
/// (`spec/refs-and-storage.md` §1): one moved into the workspace on disk
/// after it was mounted does.
#[test]
fn devices_set_gives_documents_only_in_a_folder_the_device_reads() {
    let s = Scratch::new();
    let (d, id, mut revision) = with_disk(&s);
    s.file("inner/a.md", "a");
    let inner = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("inner").to_str().unwrap()}),
    );
    assert_eq!(inner["result"]["source"]["id"], "inner", "{inner}");
    std::fs::rename(s.path.join("inner"), s.path.join("root/inner")).unwrap();
    for (sources, documents, why) in [
        (json!([]), json!(["disk"]), "not read"),
        (json!(["disk"]), json!(["main"]), "the workspace"),
        (json!(["disk"]), json!(["gone"]), "no source"),
        (
            json!(["disk", "inner"]),
            json!(["inner"]),
            "in the workspace",
        ),
    ] {
        let refused = give_documents(&d, &id, &revision, sources, documents);
        assert_eq!(
            refused["error"]["data"]["reason"], "invalid_params",
            "{why}: {refused}"
        );
        assert_eq!(
            refused["error"]["data"]["pointer"], "/devices/devices/0/documentSources/0",
            "{why}: {refused}"
        );
    }
    assert!(kept(&s)["devices"][0].get("documentSources").is_none());
    // A folder a walk does not see whole, and one that is itself an app:
    // neither could ever be written, so neither is given.
    let mut deep = String::from("deep");
    for level in 0..crate::limits::as_usize::SCAN_MAX_DEPTH {
        deep.push_str(&format!("/{level}"));
    }
    s.file(&format!("{deep}/app.html"), "<!doctype html><p>deep</p>");
    s.file("anapp/app.html", "<!doctype html><p>app</p>");
    s.file("anapp/notes/a.md", "a");
    for name in ["deep", "anapp"] {
        let mounted = shell_call(
            &d,
            "source.mount",
            json!({"path": s.path.join(name).to_str().unwrap()}),
        );
        assert_eq!(mounted["result"]["source"]["id"], name, "{mounted}");
        let refused = give_documents(&d, &id, &revision, json!([name]), json!([name]));
        assert_eq!(
            refused["error"]["data"]["pointer"], "/devices/devices/0/documentSources/0",
            "{name}: {refused}"
        );
        let read = give(&d, &id, &revision, json!([name]));
        assert!(read["result"]["revision"].is_string(), "read: {read}");
        revision = read["result"]["revision"].clone();
    }
    let given = give_documents(
        &d,
        &id,
        &revision,
        json!(["disk", "inner"]),
        json!(["disk", "disk"]),
    );
    assert_eq!(
        given["result"]["devices"]["devices"][0]["documentSources"],
        json!(["disk"]),
        "once: {given}"
    );
    assert_eq!(kept(&s)["devices"][0]["documentSources"], json!(["disk"]));
    let settings = d.device_settings(&Ctx::background());
    assert_eq!(settings.devices[0].document_sources, ["disk"]);

    let renewed = shell_call(&d, "devices.renew", json!({"id": id}));
    assert_eq!(
        renewed["result"]["devices"]["devices"][0]["documentSources"],
        json!(["disk"]),
        "a new pairing code keeps them: {renewed}"
    );
    // A folder it already holds documents in is not walked again: one
    // that grew past what a walk sees stops no other change, and gives
    // nothing when the device is minted.
    let mut grown = String::from("disk");
    for level in 0..crate::limits::as_usize::SCAN_MAX_DEPTH {
        grown.push_str(&format!("/{level}"));
    }
    s.file(&format!("{grown}/app.html"), "<!doctype html><p>deep</p>");
    let renamed = shell_call(
        &d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [
            {"id": id, "name": "Phone two", "sources": ["disk"], "documentSources": ["disk"]}
        ]}, "baseRevision": renewed["result"]["revision"]}),
    );
    assert_eq!(
        renamed["result"]["devices"]["devices"][0]["documentSources"],
        json!(["disk"]),
        "{renamed}"
    );
    let settings = d.device_settings(&Ctx::background());
    let phone = d.mint_device(&Ctx::background(), &settings.devices[0]);
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    assert!(
        hello["result"]["device"].get("documentSources").is_none(),
        "{hello}"
    );
    let renewed = renamed;
    let taken = give_documents(
        &d,
        &id,
        &renewed["result"]["revision"],
        json!(["disk"]),
        json!([]),
    );
    assert_ne!(
        taken["result"]["revision"], renewed["result"]["revision"],
        "the record changed, so its connection ends"
    );
    assert!(
        taken["result"]["devices"]["devices"][0]
            .get("documentSources")
            .is_none(),
        "{taken}"
    );
    let file = kept(&s);
    assert!(file["devices"][0].get("documentSources").is_none());
    assert_eq!(file["devices"][0]["sources"], json!(["disk"]));
}

/// What a record names for documents and `devices.set` would refuse is
/// not shown, so the shell never sends it back, and gives nothing: a
/// folder the record does not give to read, one that touches the
/// workspace — moved into it on disk after it was mounted, as no mount
/// makes one — and one that is gone. Unmounting a folder takes its
/// documents from every device with it, and a folder mounted under an id
/// a record still names for documents is no device's.
#[test]
fn documents_in_a_folder_go_with_the_folder_and_a_stale_record_gives_none() {
    let s = Scratch::new();
    let (d, id, revision) = with_disk(&s);
    s.file("disk/journal/today.md", "today\n");
    s.file("inner/a.md", "a");
    s.file("other/journal/b.md", "b");
    for name in ["inner", "other"] {
        let path = s.path.join(name);
        let mounted = shell_call(&d, "source.mount", json!({"path": path.to_str().unwrap()}));
        assert!(mounted["result"]["source"]["id"].is_string(), "{mounted}");
    }
    std::fs::rename(s.path.join("inner"), s.path.join("root/inner")).unwrap();
    let given = give_documents(
        &d,
        &id,
        &revision,
        json!(["disk", "inner"]),
        json!(["disk"]),
    );
    assert!(given["result"]["revision"].is_string(), "{given}");
    let mut file = kept(&s);
    file["devices"][0]["documentSources"] = json!(["disk", "inner", "other", "later"]);
    s.file("state/devices.json", &file.to_string());
    let got = shell_call(&d, "devices.get", json!({}));
    assert_eq!(
        got["result"]["devices"]["devices"][0]["documentSources"],
        json!(["disk"]),
        "{got}"
    );
    let settings = d.device_settings(&Ctx::background());
    let phone = d.mint_device(&Ctx::background(), &settings.devices[0]);
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    assert_eq!(
        hello["result"]["device"]["documentSources"],
        json!(["disk"]),
        "{hello}"
    );
    for (target, why) in [
        ("inner:new/a.md", "in the workspace"),
        ("other:journal/new.md", "not given to read"),
    ] {
        let made = rpc(
            &d,
            &phone,
            "file.create",
            json!({"ref": target, "content": "x"}),
        );
        assert_eq!(
            made["error"]["data"]["reason"], "forbidden",
            "{why}: {made}"
        );
    }
    let made = rpc(
        &d,
        &phone,
        "file.create",
        json!({"ref": "disk:journal/new.md", "content": "x"}),
    );
    assert!(made["result"]["revision"].is_string(), "{made}");

    s.file("later/journal/c.md", "c");
    let mounted = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("later").to_str().unwrap()}),
    );
    assert_eq!(mounted["result"]["source"]["id"], "later", "{mounted}");
    assert_eq!(
        kept(&s)["devices"][0]["documentSources"],
        json!(["disk", "inner", "other"]),
        "a folder mounted under an id a record names for documents clears it"
    );
    let gone = shell_call(&d, "source.unmount", json!({"id": "disk"}));
    assert_eq!(gone["result"], json!({}), "{gone}");
    let file = kept(&s);
    assert_eq!(file["devices"][0]["sources"], json!(["inner"]));
    assert_eq!(
        file["devices"][0]["documentSources"],
        json!(["inner", "other"])
    );
    let again = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    assert_eq!(again["result"]["source"]["id"], "disk", "{again}");
    let settings = d.device_settings(&Ctx::background());
    let phone = d.mint_device(&Ctx::background(), &settings.devices[0]);
    let made = rpc(
        &d,
        &phone,
        "file.create",
        json!({"ref": "disk:journal/late.md", "content": "x"}),
    );
    assert_eq!(
        made["error"]["data"]["reason"], "forbidden",
        "mounted again, it is given again or not at all: {made}"
    );
}

/// A device added with everything holds every switch, for what is here and
/// for what comes later (decision 40), and nothing a
/// device never holds.
#[test]
fn a_device_given_everything_holds_what_is_here_and_what_comes_later() {
    let s = Scratch::new();
    let (d, _, _) = with_disk(&s);
    s.file("root/apps/w/app.html", "<!doctype html><p>w</p>");
    s.file("root/apps/w/data/state.json", "{}");
    s.file("root/journal/day.md", "a day\n");
    s.file("disk/journal/far.md", "far\n");
    let added = shell_call(
        &d,
        "devices.add",
        json!({"name": "Window", "everything": true}),
    );
    let secret = added["result"]["secret"].as_str().expect("a secret");
    let shown = &added["result"]["devices"]["devices"][1];
    assert_eq!(shown["everything"], true, "{added}");
    assert!(
        kept(&s)["devices"][0].get("everything").is_none(),
        "not named for a device given none, so an earlier version still reads the file"
    );
    let turned = shell_call(
        &d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [shown]},
            "baseRevision": added["result"]["revision"]}),
    );
    assert_eq!(
        turned["result"]["devices"]["devices"][0]["everything"], true,
        "{turned}"
    );
    let ctx = Ctx::background();
    let settings = d.device_settings(&ctx);
    let record = settings.authenticate(secret).expect("its secret").clone();
    let phone = d.mint_device(&ctx, &record);
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    let held = &hello["result"]["device"];
    assert_eq!(held["apps"], json!(["main:apps/w"]), "{hello}");
    assert_eq!(held["documents"], true, "{hello}");
    assert_eq!(held["documentSources"], json!(["disk"]), "{hello}");
    let create = |who: &Principal, target: &str| {
        rpc(
            &d,
            who,
            "file.create",
            json!({"ref": target, "content": "{}"}),
        )
    };
    for given in [
        "main:apps/w/data/new.json",
        "main:journal/new.md",
        "disk:journal/new.md",
    ] {
        let made = create(&phone, given);
        assert!(made["result"]["revision"].is_string(), "{given}: {made}");
    }
    // What no switch gives stays the Mac's.
    for kept_back in [
        "main:apps/w/other.html",
        "main:journal/AGENTS.md",
        "disk:journal/CLAUDE.md",
        "disk:top.md",
    ] {
        let made = create(&phone, kept_back);
        assert_eq!(
            made["error"]["data"]["reason"], "forbidden",
            "{kept_back}: {made}"
        );
    }
    let mounts = rpc(&d, &phone, "source.mount", json!({"path": "/tmp"}));
    assert_eq!(mounts["error"]["data"]["reason"], "forbidden", "{mounts}");
    assert!(d.device_settings_since(&ctx, &settings).is_none());

    // An app made since joins as the device opens it.
    s.file("root/apps/later/app.html", "<!doctype html><p>later</p>");
    s.file("root/apps/later/data/state.json", "{}");
    let opened = rpc(&d, &phone, "guest.open", json!({"ref": "main:apps/later"}));
    assert_eq!(
        opened["result"]["contract"]["data"]["writable"], true,
        "{opened}"
    );
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let made = create(&guest, "main:apps/later/data/new.json");
    assert!(made["result"]["revision"].is_string(), "{made}");

    // A folder added since changes what the record gives, so the device's
    // connection ends, and it holds the folder when it connects again.
    s.file("more/journal/m.md", "m\n");
    let mounted = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("more").to_str().unwrap()}),
    );
    assert_eq!(mounted["result"]["source"]["id"], "more", "{mounted}");
    let now = d
        .device_settings_since(&ctx, &settings)
        .expect("the sources changed");
    let again = now.record(&record.id).expect("its record");
    assert_ne!(*again, record, "so its connection ends");
    let phone = d.mint_device(&ctx, again);
    let made = create(&phone, "more:journal/new.md");
    assert!(made["result"]["revision"].is_string(), "{made}");

    // Left out, as a window that does not know it leaves it, it is off.
    let got = shell_call(&d, "devices.get", json!({}));
    let id = &record.id;
    let off = shell_call(
        &d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [{"id": id, "name": "Window"}]},
            "baseRevision": got["result"]["revision"]}),
    );
    assert!(off["result"]["revision"].is_string(), "{off}");
    let settings = d.device_settings(&ctx);
    let phone = d.mint_device(&ctx, settings.record(id).unwrap());
    let made = create(&phone, "main:journal/late.md");
    assert_eq!(made["error"]["data"]["reason"], "forbidden", "{made}");
}

/// An app made while a device is connected joins only a device given
/// everything: any other opens it to read.
#[test]
fn an_app_made_since_joins_no_device_given_its_apps_by_name() {
    let s = Scratch::new();
    let (d, id, revision) = with_disk(&s);
    s.file("root/apps/w/app.html", "<!doctype html><p>w</p>");
    let given = shell_call(
        &d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [
            {"id": id, "name": "Phone", "apps": ["main:apps/w"], "documents": true}
        ]}, "baseRevision": revision}),
    );
    assert!(given["result"]["revision"].is_string(), "{given}");
    let ctx = Ctx::background();
    let phone = d.mint_device(&ctx, &d.device_settings(&ctx).devices[0]);
    s.file("root/apps/later/app.html", "<!doctype html><p>later</p>");
    let opened = rpc(&d, &phone, "guest.open", json!({"ref": "main:apps/later"}));
    assert_eq!(
        opened["result"]["contract"]["data"]["writable"], false,
        "{opened}"
    );
}

/// `source.unmount` takes the folder from every device that was given it,
/// before it goes; a folder mounted later under the same id is no
/// device's.
#[test]
fn unmounting_a_folder_takes_it_from_every_device() {
    let s = Scratch::new();
    let (d, id, revision) = with_disk(&s);
    s.file("other/b.md", "b");
    let other = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("other").to_str().unwrap()}),
    );
    assert_eq!(other["result"]["source"]["id"], "other", "{other}");
    let given = give(&d, &id, &revision, json!(["disk", "other"]));
    assert_eq!(
        given["result"]["devices"]["devices"][0]["sources"],
        json!(["disk", "other"]),
        "{given}"
    );
    let gone = shell_call(&d, "source.unmount", json!({"id": "disk"}));
    assert_eq!(gone["result"], json!({}), "{gone}");
    assert_eq!(kept(&s)["devices"][0]["sources"], json!(["other"]));
    let got = shell_call(&d, "devices.get", json!({}));
    assert_ne!(
        got["result"]["revision"], given["result"]["revision"],
        "the record changed, so its connection ends"
    );
    let again = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    assert_eq!(again["result"]["source"]["id"], "disk", "{again}");
    let got = shell_call(&d, "devices.get", json!({}));
    assert_eq!(
        got["result"]["devices"]["devices"][0]["sources"],
        json!(["other"]),
        "mounted again, it is given again or not at all: {got}"
    );
    // A file that does not parse authenticates no one and gives nothing:
    // it is left as it is, and the folder still goes.
    s.file("state/devices.json", "{ broken");
    let gone = shell_call(&d, "source.unmount", json!({"id": "other"}));
    assert_eq!(gone["result"], json!({}), "{gone}");
    assert_eq!(s.text("state/devices.json").as_deref(), Some("{ broken"));
}

/// A record may still name a source that is gone: one an earlier version
/// of artidir unmounted, or a hand wrote. It is not shown, it gives
/// nothing, and a folder mounted under that id clears it.
#[test]
fn a_source_a_record_still_names_is_not_shown_and_a_folder_mounted_under_it_is_no_device_s() {
    let s = Scratch::new();
    let (d, id, revision) = with_disk(&s);
    let given = give(&d, &id, &revision, json!(["disk"]));
    assert!(given["result"]["revision"].is_string(), "{given}");
    let mut file = kept(&s);
    file["devices"][0]["sources"] = json!(["disk", "later"]);
    s.file("state/devices.json", &file.to_string());
    let got = shell_call(&d, "devices.get", json!({}));
    assert_eq!(
        got["result"]["devices"]["devices"][0]["sources"],
        json!(["disk"]),
        "{got}"
    );
    let settings = d.device_settings(&Ctx::background());
    let phone = d.mint_device(&Ctx::background(), &settings.devices[0]);
    let listed = rpc(&d, &phone, "source.list", json!({}));
    assert!(
        !listed.to_string().contains("later"),
        "nothing of it: {listed}"
    );
    s.file("later/c.md", "c");
    let mounted = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("later").to_str().unwrap()}),
    );
    assert_eq!(mounted["result"]["source"]["id"], "later", "{mounted}");
    assert_eq!(kept(&s)["devices"][0]["sources"], json!(["disk"]));
    let settings = d.device_settings(&Ctx::background());
    let phone = d.mint_device(&Ctx::background(), &settings.devices[0]);
    let read = rpc(&d, &phone, "file.read", json!({"ref": "later:c.md"}));
    assert_eq!(
        read["error"]["data"]["reason"], "forbidden",
        "mounted, and not given: {read}"
    );
    let far = rpc(&d, &phone, "file.read", json!({"ref": "disk:far.md"}));
    assert_eq!(far["result"]["content"], "far\n", "{far}");
}

/// When `devices.json` cannot be read, what it gives cannot be told: a
/// folder is not unmounted, since a record naming it would outlive it, and
/// a folder that would take a new id is not mounted, since a record may
/// name that id. Nothing changes either time.
#[test]
fn a_folder_neither_goes_nor_comes_while_devices_json_cannot_be_read() {
    let s = Scratch::new();
    s.file("root/a.md", "main");
    s.file("disk/far.md", "far\n");
    s.file("later/c.md", "c");
    let d = machine(&s);
    let path = |name: &str| json!({"path": s.path.join(name).to_str().unwrap()});
    let mounted = shell_call(&d, "source.mount", path("disk"));
    assert_eq!(mounted["result"]["source"]["id"], "disk", "{mounted}");
    s.dir("state/devices.json");
    let ids = || -> Vec<String> {
        shell_call(&d, "source.list", json!({}))["result"]["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .map(|s| s["id"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    let gone = shell_call(&d, "source.unmount", json!({"id": "disk"}));
    assert!(gone["error"].is_object(), "{gone}");
    assert_eq!(ids(), ["main", "disk"], "it stays");
    let again = shell_call(&d, "source.mount", path("disk"));
    assert_eq!(
        again["result"]["source"]["id"], "disk",
        "a folder already a source takes no id: {again}"
    );
    let later = shell_call(&d, "source.mount", path("later"));
    assert!(later["error"].is_object(), "{later}");
    assert_eq!(ids(), ["main", "disk"], "it does not come");
}

/// A device's documents never make a file that a manifest at or above it
/// names as its entry: a manifest may name a Markdown or text file, and
/// that create would make an app.
#[test]
fn a_device_never_creates_a_document_a_manifest_names_as_its_entry() {
    let s = Scratch::new();
    s.dir("root/journal/data/days");
    let d = machine(&s);
    let added = shell_call(&d, "devices.add", json!({"name": "Phone"}));
    let id = added["result"]["id"].as_str().unwrap().to_owned();
    let set = shell_call(
        &d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "port": 7790, "devices": [
            {"id": id, "name": "Phone", "documents": true}
        ]}, "baseRevision": added["result"]["revision"]}),
    );
    assert!(set["result"].is_object(), "{set}");
    let settings = d.device_settings(&Ctx::background());
    let phone = d.mint_device(&Ctx::background(), &settings.devices[0]);
    // Named once the device holds its grant, which left nothing out.
    s.file(
        "root/journal/arti.json",
        r#"{ "arti": 2, "entry": "data/days/today.md" }"#,
    );
    let create = |r: &str| rpc(&d, &phone, "file.create", json!({"ref": r, "content": "x"}));
    assert_eq!(
        create("main:journal/data/days/Today.md")["error"]["data"]["reason"],
        "forbidden"
    );
    assert!(
        create("main:journal/data/days/other.md")
            .get("result")
            .is_some()
    );
    assert_eq!(
        create("main:journal/other.md")["error"]["data"]["reason"],
        "forbidden",
        "outside the data/ of a folder whose manifest names an entry"
    );
}

/// A device's name may carry a variation selector, a tag, or a filler,
/// which the rule that shows text a person reads escapes or drops where it
/// means nothing: a file that holds one is still taken whole, so no device
/// loses its access, and a new name may carry one. What reorders or hides
/// words as a name stays refused.
#[test]
fn a_devices_name_may_carry_an_emojis_selector_and_never_an_override() {
    let h = Harness::new();
    let heart = "Kitchen \u{2764}\u{fe0f} phone\u{fe0f}";
    let record = json!({"version": 1, "devices": [{
        "id": "d-00000000000000a3", "name": heart,
        "secret": crate::rpc::secret_digest("s"), "apps": [], "documents": false
    }]});
    h.s.file("state/devices.json", &record.to_string());
    let got = h.ok("devices.get", json!({}));
    assert_eq!(got["devices"]["devices"][0]["name"], heart, "{got}");
    let flag = "\u{1f3f4}\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f} tablet";
    let added = h.ok("devices.add", json!({"name": flag}));
    assert_eq!(added["devices"]["devices"][1]["name"], flag, "{added}");
    let (reason, data) = h.fails("devices.add", json!({"name": "pay \u{202e}bob"}));
    assert_eq!(
        (reason.as_str(), &data["pointer"]),
        ("invalid_params", &json!("/name"))
    );
}

/// A device's name is one history keeps apart, as it writes the device's
/// writes (decision 40): a name that shows nothing,
/// or as another device's shows, is refused when a device is added or
/// renamed, judged against the file the change asks for, so two devices
/// may trade names. A file that holds such names from before is still
/// taken whole and changed, a name kept as it was not asked again.
#[test]
fn a_devices_name_is_refused_when_its_key_is_another_devices() {
    let h = Harness::new();
    // Each pair has one key: a selector or a joiner the rule keeps never
    // tells two devices apart, nor do a flag's tags.
    let pairs = [
        ("Watch \u{231a}\u{fe0f}", "Watch \u{231a}"),
        ("Pad \u{a9}\u{fe0e}", "Pad \u{a9}"),
        ("\u{a9}\u{a9}", "\u{a9}\u{200d}\u{a9}"),
        ("Kitchen \u{2764}", "Kitchen \u{2764}\u{fe0f}"),
        (
            "Team \u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
            "Team \u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
        ),
    ];
    for (first, _) in pairs {
        h.ok("devices.add", json!({"name": first}));
    }
    for (_, second) in pairs {
        let (reason, data) = h.fails("devices.add", json!({"name": second}));
        assert_eq!(
            (reason.as_str(), &data["pointer"]),
            ("invalid_params", &json!("/name")),
            "{second:?}: {data}"
        );
    }
}

#[test]
fn a_devices_name_is_kept_apart_from_every_others_when_given() {
    let h = Harness::new();
    let phone = h.ok("devices.add", json!({"name": "Phone"}));
    for name in [
        "Phone",
        " Phone\u{fe0f} ",
        "Ph\u{200d}one",
        "\u{fe0f}",
        "\u{200d}\u{200c}",
    ] {
        let (reason, data) = h.fails("devices.add", json!({"name": name}));
        assert_eq!(
            (reason.as_str(), &data["pointer"]),
            ("invalid_params", &json!("/name")),
            "{name:?}: {data}"
        );
    }
    let tablet = h.ok("devices.add", json!({"name": "Tablet"}));
    let (phone_id, tablet_id) = (phone["id"].clone(), tablet["id"].clone());
    let before = h.s.text("state/devices.json");
    let (reason, data) = h.fails(
        "devices.set",
        json!({"devices": {"version": 1, "on": false, "devices": [
            {"id": phone_id, "name": "Phone"},
            {"id": tablet_id, "name": "Phone\u{fe0e}"}
        ]}, "baseRevision": tablet["revision"]}),
    );
    assert_eq!(
        (reason.as_str(), &data["pointer"]),
        ("invalid_params", &json!("/devices/devices/1/name")),
        "{data}"
    );
    assert_eq!(h.s.text("state/devices.json"), before, "nothing written");
    let traded = h.ok(
        "devices.set",
        json!({"devices": {"version": 1, "on": false, "devices": [
            {"id": phone_id, "name": "Tablet"},
            {"id": tablet_id, "name": "Phone"}
        ]}, "baseRevision": tablet["revision"]}),
    );
    assert_eq!(traded["devices"]["devices"][0]["name"], "Tablet");

    let twins = json!({"version": 1, "devices": [
        {"id": "d-00000000000000b1", "name": "Phone", "secret": crate::rpc::secret_digest("a")},
        {"id": "d-00000000000000b2", "name": "Phone", "secret": crate::rpc::secret_digest("b")},
        {"id": "d-00000000000000b3", "name": "Tablet", "secret": crate::rpc::secret_digest("c")}
    ]});
    h.s.file("state/devices.json", &twins.to_string());
    let read = h.ok("devices.get", json!({}));
    assert_eq!(
        read["devices"]["devices"].as_array().unwrap().len(),
        3,
        "{read}"
    );
    let on = h.ok(
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [
            {"id": "d-00000000000000b1", "name": "Phone"},
            {"id": "d-00000000000000b2", "name": "Phone"},
            {"id": "d-00000000000000b3", "name": "Tablet"}
        ]}, "baseRevision": read["revision"]}),
    );
    assert_eq!(on["devices"]["on"], true, "names kept as they were: {on}");
    let (reason, data) = h.fails(
        "devices.set",
        json!({"devices": {"version": 1, "on": false, "devices": [
            {"id": "d-00000000000000b1", "name": "Phone"},
            {"id": "d-00000000000000b2", "name": "Phone"},
            {"id": "d-00000000000000b3", "name": "Phone"}
        ]}, "baseRevision": on["revision"]}),
    );
    assert_eq!(
        (reason.as_str(), &data["pointer"]),
        ("invalid_params", &json!("/devices/devices/2/name")),
        "{data}"
    );
    let (reason, _) = h.fails("devices.add", json!({"name": "Phone"}));
    assert_eq!(reason, "invalid_params");
}
