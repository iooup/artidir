use super::secret_digest;
use crate::limits;
use crate::policy::{Principal, PrincipalKind};
use crate::refs::SourceId;
use crate::rpc::api::METHODS;
use crate::rpc::{Config, Ctx, DeviceSettings, Dispatcher, SourceConfig};
use crate::testing::{Scratch, on_fake_clock, rpc};
use serde_json::{Value, json};

/// A test secret, never a real one: 64 lowercase hex digits.
const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
const ID: &str = "d-0123456789abcdef";

/// One device, `Test phone`, with `SECRET`, and the listener `on`.
fn one(on: bool) -> Value {
    json!({"version": 1, "on": on, "port": 7790, "devices": [
        {"id": ID, "name": "Test phone", "secret": secret_digest(SECRET)}
    ]})
}

fn write(s: &Scratch, value: &Value) {
    s.file("state/devices.json", &value.to_string());
}

fn settings(s: &Scratch, d: &Dispatcher, value: &Value) -> DeviceSettings {
    write(s, value);
    d.device_settings(&Ctx::background())
}

/// A dispatcher over `main` at `root/` and another source, `notes`, at
/// `notes/`, with machine state in `state/`.
fn two_sources(s: &Scratch) -> Dispatcher {
    s.dir("notes");
    s.file("notes/far.md", "far\n");
    on_fake_clock(Config {
        sources: vec![
            SourceConfig {
                id: "main".into(),
                root: s.root_path(),
            },
            SourceConfig {
                id: "notes".into(),
                root: s.path.join("notes"),
            },
        ],
        state: Some(s.path.join("state")),
        workspace: None,
    })
}

/// The device `one` names, authenticated and minted.
fn device(s: &Scratch, d: &Dispatcher) -> Principal {
    let read = settings(s, d, &one(true));
    let record = read
        .authenticate(SECRET)
        .expect("the secret is the device's");
    d.mint_device(&Ctx::background(), record)
}

fn reason(response: &Value) -> &str {
    response["error"]["data"]["reason"].as_str().unwrap_or("")
}

#[test]
fn the_secret_authenticates_its_device_only_while_the_listener_is_on() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let absent = d.device_settings(&ctx);
    assert!(!absent.on, "off while the file is absent");
    assert!(absent.authenticate(SECRET).is_none());

    let off = settings(&s, &d, &one(false));
    assert!(off.authenticate(SECRET).is_none(), "off: no one");

    let on = settings(&s, &d, &one(true));
    assert_eq!(on.port, Some(7790));
    let found = on.authenticate(SECRET).expect("its own secret");
    assert_eq!((found.id.as_str(), found.name.as_str()), (ID, "Test phone"));
    assert!(found.apps.is_empty() && !found.documents);
    assert!(on.authenticate(OTHER).is_none(), "another secret");
    assert!(
        on.authenticate(&SECRET.to_uppercase()).is_none(),
        "the secret's text, exactly"
    );
    assert!(
        on.authenticate(&secret_digest(SECRET)).is_none(),
        "not the digest"
    );
    assert!(on.authenticate("").is_none());
}

#[test]
fn a_file_that_breaks_a_rule_authenticates_no_one() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let device = |patch: Value| {
        let mut entry = json!({"id": ID, "name": "Test phone", "secret": secret_digest(SECRET)});
        for (key, value) in patch.as_object().unwrap() {
            entry[key] = value.clone();
        }
        json!({"version": 1, "on": true, "devices": [entry]})
    };
    let many: Vec<Value> = (0..=limits::DEVICES_MAX)
        .map(|n| {
            json!({"id": format!("d-{n:016x}"), "name": format!("Phone {n}"),
                "secret": secret_digest(&format!("{n:064x}"))})
        })
        .collect();
    let broken = [
        ("another version", json!({"version": 2, "on": true})),
        (
            "a field it does not name",
            json!({"version": 1, "on": true, "x": 1}),
        ),
        (
            "a port below 1024",
            json!({"version": 1, "on": true, "port": 80}),
        ),
        (
            "a port above 65535",
            json!({"version": 1, "on": true, "port": 70000}),
        ),
        (
            "an id the core did not make",
            device(json!({"id": "phone"})),
        ),
        (
            "an id in capitals",
            device(json!({"id": "d-0123456789ABCDEF"})),
        ),
        ("an empty name", device(json!({"name": " "}))),
        (
            "a name above WriterNameMaxBytes",
            device(json!({"name": "n".repeat(limits::as_usize::WRITER_NAME_MAX_BYTES + 1)})),
        ),
        ("the secret itself", device(json!({"secret": SECRET}))),
        (
            "a digest of another kind",
            device(json!({"secret": "md5:00"})),
        ),
        (
            "an app outside main",
            device(json!({"apps": ["notes:apps/x"]})),
        ),
        (
            "an app that is not a Ref",
            device(json!({"apps": ["main:../x"]})),
        ),
        (
            "main among its sources",
            device(json!({"sources": ["main"]})),
        ),
        (
            "a source that is no id",
            device(json!({"sources": ["Not An Id"]})),
        ),
        (
            "main among the sources it writes documents in",
            device(json!({"documentSources": ["main"]})),
        ),
        (
            "a source to write documents in that is no id",
            device(json!({"sources": ["notes"], "documentSources": ["Not An Id"]})),
        ),
        (
            "a field a device does not have",
            device(json!({"admin": true})),
        ),
        (
            "more than DevicesMax devices",
            json!({"version": 1, "on": true, "devices": many}),
        ),
        (
            "one id twice",
            json!({"version": 1, "on": true, "devices": [
                {"id": ID, "name": "A", "secret": secret_digest(SECRET)},
                {"id": ID, "name": "B", "secret": secret_digest(OTHER)}]}),
        ),
        (
            "one secret twice",
            json!({"version": 1, "on": true, "devices": [
                {"id": ID, "name": "A", "secret": secret_digest(SECRET)},
                {"id": "d-1111111111111111", "name": "B", "secret": secret_digest(SECRET)}]}),
        ),
    ];
    for (why, value) in broken {
        let read = settings(&s, &d, &value);
        assert!(!read.on, "{why}: off");
        assert!(read.devices.is_empty(), "{why}: no device");
        assert!(read.authenticate(SECRET).is_none(), "{why}");
    }
    s.file("state/devices.json", "{ not json");
    assert!(d.device_settings(&Ctx::background()).devices.is_empty());
    let pad = "x".repeat(limits::as_usize::SETTINGS_MAX_BYTES);
    let mut large = one(true);
    large["devices"][0]["name"] = json!("Test phone");
    let text = large
        .to_string()
        .replacen('{', &format!("{{\"pad\":\"{pad}\","), 1);
    s.file("state/devices.json", &text);
    assert!(
        d.device_settings(&Ctx::background())
            .authenticate(SECRET)
            .is_none(),
        "above SettingsMaxBytes"
    );
}

#[test]
fn a_change_to_the_file_is_told_by_its_stat() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let before = settings(&s, &d, &one(true));
    assert!(
        d.device_settings_since(&ctx, &before).is_none(),
        "as it was"
    );
    let mut renamed = one(true);
    renamed["devices"][0]["name"] = json!("Renamed phone");
    write(&s, &renamed);
    let after = d
        .device_settings_since(&ctx, &before)
        .expect("a new size tells");
    assert_eq!(after.record(ID).unwrap().name, "Renamed phone");
    assert!(d.device_settings_since(&ctx, &after).is_none());
}

/// A record of the same size, its modification time set back to what it
/// was, is still told: replaced by a rename, by its inode; written in
/// place, by its change time, which no program sets.
#[test]
fn a_record_of_the_same_size_and_time_is_told_by_its_inode_and_change_time() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let path = s.path.join("state/devices.json");
    let before = settings(&s, &d, &one(true));
    let was = std::fs::metadata(&path).unwrap().modified().unwrap();
    let named = |name: &str| {
        let mut value = one(true);
        value["devices"][0]["name"] = json!(name);
        value.to_string()
    };
    assert_eq!(named("Test phone").len(), named("Test phonf").len());

    // Replaced by a rename, as artidir writes it.
    let next = s.path.join("state/devices.json.next");
    std::fs::write(&next, named("Test phonf")).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&next)
        .unwrap()
        .set_modified(was)
        .unwrap();
    std::fs::rename(&next, &path).unwrap();
    let renamed = d
        .device_settings_since(&ctx, &before)
        .expect("a new inode tells");
    assert_eq!(renamed.record(ID).unwrap().name, "Test phonf");

    // Written in place, after the system's clock has moved on.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut file = std::fs::File::options().write(true).open(&path).unwrap();
    std::io::Write::write_all(&mut file, named("Test phong").as_bytes()).unwrap();
    file.set_modified(was).unwrap();
    drop(file);
    let rewritten = d
        .device_settings_since(&ctx, &renamed)
        .expect("a new change time tells");
    assert_eq!(rewritten.record(ID).unwrap().name, "Test phong");
    assert!(d.device_settings_since(&ctx, &rewritten).is_none());
}

#[test]
fn a_device_reads_lists_and_watches_the_workspace_and_nothing_else() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let d = two_sources(&s);
    let phone = device(&s, &d);
    let read = rpc(
        &d,
        &phone,
        "file.read",
        json!({"ref": "main:notes/hello.md"}),
    );
    assert_eq!(read["result"]["content"], "hello\n", "{read}");
    let listed = rpc(&d, &phone, "catalog.list", json!({"ref": "main:notes"}));
    assert!(listed["result"]["entries"].is_array(), "{listed}");
    let watched = rpc(
        &d,
        &phone,
        "watch.subscribe",
        json!({"refs": ["main:notes/hello.md"]}),
    );
    assert!(watched["result"]["subscription"].is_string(), "{watched}");
    for (method, params) in [
        ("file.read", json!({"ref": "notes:far.md"})),
        ("catalog.list", json!({"ref": "notes:."})),
        ("watch.subscribe", json!({"refs": ["notes:far.md"]})),
        (
            "file.write",
            json!({"ref": "main:notes/hello.md", "content": "x", "baseRevision": read["result"]["revision"]}),
        ),
        (
            "file.create",
            json!({"ref": "main:notes/new.md", "content": "x"}),
        ),
    ] {
        let refused = rpc(&d, &phone, method, params);
        assert_eq!(reason(&refused), "forbidden", "{method}: {refused}");
    }
    assert_eq!(s.text("root/notes/hello.md").unwrap(), "hello\n");
    assert!(!s.exists("root/notes/new.md"));
    let sources = rpc(&d, &phone, "source.list", json!({}));
    let ids: Vec<&Value> = sources["result"]["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| &s["id"])
        .collect();
    assert_eq!(ids, [&json!("main")], "{sources}");
}

/// `spec/api.md` §3: what a device may call, and nothing else.
const DEVICE_METHODS: [&str; 29] = [
    "app.state",
    "artifact.inspect",
    "catalog.agents",
    "catalog.apps",
    "catalog.list",
    "catalog.search",
    "catalog.waiting",
    "core.contract",
    "core.hello",
    "file.create",
    "file.read",
    "file.write",
    "guest.close",
    "guest.open",
    "history.list",
    "history.plan",
    "history.read",
    "history.restore",
    "history.undo",
    "inbox.send",
    "proposals.accept",
    "proposals.list",
    "proposals.read",
    "proposals.reject",
    "source.list",
    "waiting.answer",
    "waiting.prune",
    "watch.subscribe",
    "watch.unsubscribe",
];

#[test]
fn a_device_is_refused_every_method_that_does_not_name_it() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let phone = device(&s, &d);
    let named: Vec<&str> = METHODS
        .iter()
        .filter(|m| m.principals.contains(&PrincipalKind::Device))
        .map(|m| m.name)
        .collect();
    assert_eq!(named, DEVICE_METHODS);
    for method in METHODS
        .iter()
        .filter(|m| !m.principals.contains(&PrincipalKind::Device))
    {
        let refused = rpc(&d, &phone, method.name, json!({}));
        assert_eq!(reason(&refused), "forbidden", "{}: {refused}", method.name);
    }
}

#[test]
fn core_hello_tells_a_device_what_it_holds_and_no_one_else() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let phone = device(&s, &d);
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    assert_eq!(
        hello["result"]["device"],
        json!({"id": ID, "name": "Test phone", "apps": [], "documents": false}),
        "{hello}"
    );
    assert!(!hello.to_string().contains("sha256:"), "never a digest");
    let shell = rpc(&d, &Principal::shell(), "core.hello", json!({}));
    assert!(shell["result"].get("device").is_none(), "{shell}");
    d.end(&phone);
    let ended = rpc(&d, &phone, "core.hello", json!({}));
    assert!(ended["result"].get("device").is_none(), "{ended}");
}

/// An app asking for a host and a folder, which the shell grants and
/// binds in the Mac's window.
fn granted_app(s: &Scratch, d: &Dispatcher) {
    s.file("root/apps/w/app.html", "<!doctype html><p>w</p>");
    s.file(
        "root/apps/w/arti.json",
        r#"{"arti": 2, "network": ["api.example.com"], "folders": {"notes": {}}}"#,
    );
    s.file("root/apps/w/data/state.json", "{}");
    s.file("root/notes/hello.md", "hello\n");
    let shell = Principal::shell();
    let granted = rpc(d, &shell, "consent.grant", json!({"ref": "main:apps/w"}));
    assert_eq!(
        granted["result"]["contract"]["network"]["consent"], "granted",
        "{granted}"
    );
    let bound = rpc(
        d,
        &shell,
        "consent.bind",
        json!({"ref": "main:apps/w", "name": "notes", "folder": "main:notes"}),
    );
    assert!(bound["result"]["contract"].is_object(), "{bound}");
}

#[test]
fn a_device_s_guest_holds_no_consented_host_and_no_write() {
    let s = Scratch::new();
    let d = s.dispatcher();
    granted_app(&s, &d);
    let consents = s.text("state/consents.json");
    let phone = device(&s, &d);
    let opened = rpc(&d, &phone, "guest.open", json!({"ref": "main:apps/w"}));
    let contract = &opened["result"]["contract"];
    assert_eq!(contract["network"]["consent"], "required", "{opened}");
    assert_eq!(contract["data"]["writable"], false, "{opened}");
    let html = opened["result"]["entry"]["html"].as_str().unwrap();
    assert!(!html.contains("api.example.com"), "no host in its policy");
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let own = rpc(
        &d,
        &guest,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    assert!(own["result"]["revision"].is_string(), "{own}");
    let read = rpc(
        &d,
        &guest,
        "file.read",
        json!({"ref": "main:apps/w/data/state.json"}),
    );
    let saved = rpc(
        &d,
        &guest,
        "file.write",
        json!({"ref": "main:apps/w/data/state.json", "content": "{\"a\":1}",
            "baseRevision": read["result"]["revision"]}),
    );
    assert_eq!(reason(&saved), "forbidden", "{saved}");
    for (method, params) in [
        ("artifact.inspect", json!({"ref": "main:apps/w"})),
        ("app.state", json!({"ref": "main:apps/w"})),
    ] {
        let seen = rpc(&d, &phone, method, params);
        let network = &seen["result"]["contract"]["network"];
        assert_ne!(network["consent"], "granted", "{method}: {seen}");
    }
    assert_eq!(
        s.text("state/consents.json"),
        consents,
        "nothing of the Mac's consents changed"
    );
    let mac = rpc(
        &d,
        &Principal::shell(),
        "guest.open",
        json!({"ref": "main:apps/w"}),
    );
    assert_eq!(
        mac["result"]["contract"]["network"]["consent"], "granted",
        "the Mac's window keeps what the user gave"
    );
}

/// An app at `main:apps/w` with its request `notes` bound to `folder`.
fn bind(d: &Dispatcher, folder: &str) {
    let bound = rpc(
        d,
        &Principal::shell(),
        "consent.bind",
        json!({"ref": "main:apps/w", "name": "notes", "folder": folder}),
    );
    assert!(bound["result"]["contract"].is_object(), "{bound}");
}

/// What the guest answers for `file` of its folder `notes`.
fn through(d: &Dispatcher, guest: &Principal, file: &str) -> Value {
    rpc(
        d,
        guest,
        "tool.call",
        json!({"name": "arti_read", "arguments": {"app": "main:apps/w", "folder": "notes", "file": file}}),
    )
}

/// An app that asks for one folder, in a scratch of two sources.
fn asking(s: &Scratch) -> Dispatcher {
    s.file("root/apps/w/app.html", "<!doctype html><p>w</p>");
    s.file(
        "root/apps/w/arti.json",
        r#"{"arti": 2, "folders": {"notes": {}}}"#,
    );
    s.file("root/diary/day.md", "a day\n");
    s.file("notes/deep/one.md", "one\n");
    two_sources(s)
}

/// The device's guest of `main:apps/w`, and what opening it answered.
fn opened(d: &Dispatcher, phone: &Principal) -> (Principal, Value) {
    let opened = rpc(d, phone, "guest.open", json!({"ref": "main:apps/w"}));
    let instance = opened["result"]["instance"].as_str().expect("it opens");
    (Principal::guest(instance), opened)
}

/// A folder the user bound to an app on the Mac follows the app to a
/// device, where the device itself reads that folder (decision 40):
/// to read, never to write. The guest is not told where it
/// is; the device, which reads there, is.
#[test]
fn a_device_s_guest_reads_the_folder_bound_to_its_app_where_the_device_reads_it() {
    let s = Scratch::new();
    let d = asking(&s);
    bind(&d, "notes:deep");
    let plain = device(&s, &d);
    let (guest, opening) = opened(&d, &plain);
    let folder = &opening["result"]["contract"]["folders"][0];
    assert_eq!(folder["consent"], "required", "{opening}");
    assert!(folder.get("folder").is_none(), "{opening}");
    assert_eq!(reason(&through(&d, &guest, "one.md")), "forbidden");
    d.end(&plain);

    let mut file = one(true);
    file["devices"][0]["sources"] = json!(["notes"]);
    let read = settings(&s, &d, &file);
    let phone = d.mint_device(&Ctx::background(), read.authenticate(SECRET).unwrap());
    let (guest, opening) = opened(&d, &phone);
    let folder = &opening["result"]["contract"]["folders"][0];
    assert_eq!(folder["consent"], "granted", "{opening}");
    assert_eq!(folder["folder"], "notes:deep", "{opening}");
    let note = through(&d, &guest, "one.md");
    assert_eq!(note["result"]["content"], "one\n", "{note}");
    // What the phone hands the page as it opens: the folder is there to
    // read, and which one it is stays unsaid.
    let told = rpc(&d, &phone, "app.state", json!({"ref": "main:apps/w"}));
    assert_eq!(
        told["result"]["folders"],
        json!([{"granted": true, "name": "notes"}]),
        "{told}"
    );
    assert!(!told.to_string().contains("notes:deep"), "{told}");
    let far = rpc(&d, &guest, "file.read", json!({"ref": "notes:far.md"}));
    assert_eq!(reason(&far), "forbidden", "beside the folder: {far}");
    let written = rpc(
        &d,
        &guest,
        "file.create",
        json!({"ref": "notes:deep/two.md", "content": "x"}),
    );
    assert_eq!(reason(&written), "forbidden", "{written}");
}

/// The Mac's window and the listener are two processes over one machine
/// state: a folder taken back in one, or changed for another, ends in the
/// guests the other's devices hold at its next look.
#[test]
fn a_folder_taken_back_on_the_mac_ends_for_a_device_s_open_guest() {
    let s = Scratch::new();
    let mac = asking(&s);
    let listener = two_sources(&s);
    let ctx = Ctx::background();
    bind(&mac, "main:diary");
    let phone = device(&s, &listener);
    let (guest, _) = opened(&listener, &phone);
    listener.end_unbound_folders(&ctx, ID);
    let note = through(&listener, &guest, "day.md");
    assert_eq!(note["result"]["content"], "a day\n", "{note}");
    let watched = rpc(
        &listener,
        &guest,
        "watch.subscribe",
        json!({"dir": "main:diary"}),
    );
    let watch = watched["result"]["subscription"].as_str().expect("a watch");

    let taken = rpc(
        &mac,
        &Principal::shell(),
        "consent.unbind",
        json!({"ref": "main:apps/w", "name": "notes"}),
    );
    assert!(taken["result"].is_object(), "{taken}");
    listener.end_unbound_folders(&ctx, ID);
    assert_eq!(reason(&through(&listener, &guest, "day.md")), "forbidden");
    assert!(
        !listener.watch.unsubscribe(&guest, watch),
        "its watch ended"
    );

    // Opened again under the one it is bound to now, then bound elsewhere.
    bind(&mac, "main:diary");
    let (again, _) = opened(&listener, &phone);
    listener.end_unbound_folders(&ctx, ID);
    assert!(through(&listener, &again, "day.md")["result"].is_object());
    s.dir("root/other");
    bind(&mac, "main:other");
    listener.end_unbound_folders(&ctx, ID);
    assert_eq!(reason(&through(&listener, &again, "day.md")), "forbidden");
}

/// A database follows its app to a device as a bound folder does: one of
/// the app's own with the app, another program's where the device reads the
/// file, and one taken back on the Mac at the listener's next look.
#[test]
fn a_device_s_guest_queries_what_its_device_reads_until_the_mac_takes_it_back() {
    let s = Scratch::new();
    let mac = asking(&s);
    s.file(
        "root/apps/w/arti.json",
        r#"{"arti": 2, "databases": {"own": {"file": "own.db"}, "far": {}}}"#,
    );
    s.file("root/apps/w/data/own.db", "SQLite format 3\0");
    s.file("notes/far.db", "SQLite format 3\0");
    let bound = rpc(
        &mac,
        &Principal::shell(),
        "consent.bindDatabase",
        json!({"ref": "main:apps/w", "name": "far", "file": "notes:far.db"}),
    );
    assert!(bound["result"].is_object(), "{bound}");
    let listener = two_sources(&s)
        .with_query(|_, _, _| Ok(br#"{"columns":["n"],"rows":[],"truncated":false}"#.to_vec()));
    let query = |guest: &Principal, name: &str| {
        let answer = rpc(
            &listener,
            guest,
            "tool.call",
            json!({"name": "arti_query", "arguments": {"app": "main:apps/w", "database": name, "sql": "select 1"}}),
        );
        match answer.get("result") {
            Some(_) => "rows".to_owned(),
            None => reason(&answer).to_owned(),
        }
    };
    let plain = device(&s, &listener);
    let (guest, _) = opened(&listener, &plain);
    assert_eq!(query(&guest, "own"), "rows");
    assert_eq!(
        query(&guest, "far"),
        "forbidden",
        "the device reads no such file"
    );
    listener.end(&plain);

    let mut file = one(true);
    file["devices"][0]["sources"] = json!(["notes"]);
    let read = settings(&s, &listener, &file);
    let ctx = Ctx::background();
    let phone = listener.mint_device(&ctx, read.authenticate(SECRET).unwrap());
    let (guest, _) = opened(&listener, &phone);
    listener.end_unbound_folders(&ctx, ID);
    assert_eq!(query(&guest, "far"), "rows");
    let taken = rpc(
        &mac,
        &Principal::shell(),
        "consent.unbindDatabase",
        json!({"ref": "main:apps/w", "name": "far"}),
    );
    assert!(taken["result"].is_object(), "{taken}");
    listener.end_unbound_folders(&ctx, ID);
    assert_eq!(query(&guest, "far"), "forbidden");
    assert_eq!(query(&guest, "own"), "rows", "no record gives it");
}

/// A guest a device opens holds no key the user bound in the Mac's
/// window, as it holds no consented host: the desktop host's check
/// refuses it, and the device is told no key is bound, and never which
/// (`spec/format.md` §3.9).
#[test]
fn a_device_s_guest_holds_no_key() {
    let s = Scratch::new();
    let d = s.dispatcher();
    s.file("root/apps/k/app.html", "<p>k</p>");
    s.file(
        "root/apps/k/arti.json",
        r#"{"arti": 2, "network": ["api.example.com"], "keys": {"summaries": {"host": "api.example.com"}}}"#,
    );
    let shell = Principal::shell();
    rpc(&d, &shell, "consent.grant", json!({"ref": "main:apps/k"}));
    let bound = rpc(
        &d,
        &shell,
        "consent.bindKey",
        json!({"ref": "main:apps/k", "name": "summaries", "key": "work-key"}),
    );
    assert_eq!(
        bound["result"]["contract"]["keys"][0]["consent"], "granted",
        "{bound}"
    );
    let phone = device(&s, &d);
    let opened = rpc(&d, &phone, "guest.open", json!({"ref": "main:apps/k"}));
    assert_eq!(
        opened["result"]["contract"]["keys"][0]["consent"], "required",
        "{opened}"
    );
    let instance = opened["result"]["instance"].as_str().unwrap();
    let asked = rpc(
        &d,
        &shell,
        "guest.key",
        json!({"instance": instance, "name": "summaries"}),
    );
    assert_eq!(reason(&asked), "forbidden", "{asked}");
    for (method, params) in [
        ("artifact.inspect", json!({"ref": "main:apps/k"})),
        ("app.state", json!({"ref": "main:apps/k"})),
    ] {
        let seen = rpc(&d, &phone, method, params).to_string();
        assert!(!seen.contains("work-key"), "{method}: {seen}");
        assert!(!seen.contains("\"granted\":true"), "{method}: {seen}");
    }
    let mac = rpc(&d, &shell, "guest.open", json!({"ref": "main:apps/k"}));
    let instance = mac["result"]["instance"].as_str().unwrap();
    let asked = rpc(
        &d,
        &shell,
        "guest.key",
        json!({"instance": instance, "name": "summaries"}),
    );
    assert_eq!(
        asked["result"]["key"], "work-key",
        "the Mac's window keeps it: {asked}"
    );
}

/// What a device's guest asks of its own app answers as a device would
/// be answered: never the Mac's consent, and no write to the Mac's
/// records, even where a binding no longer holds (decision 40).
#[test]
fn a_device_s_guest_is_told_its_own_bounded_contract_and_changes_no_consent() {
    let s = Scratch::new();
    let d = s.dispatcher();
    granted_app(&s, &d);
    let phone = device(&s, &d);
    let opened = rpc(&d, &phone, "guest.open", json!({"ref": "main:apps/w"}));
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    // The manifest no longer asks for the folder the user bound: the Mac's
    // next read of its contract would end that binding.
    s.file(
        "root/apps/w/arti.json",
        r#"{"arti": 2, "network": ["api.example.com"]}"#,
    );
    let consents = s.text("state/consents.json");
    let inspected = rpc(
        &d,
        &guest,
        "artifact.inspect",
        json!({"ref": "main:apps/w"}),
    );
    let contract = &inspected["result"]["contract"];
    assert_eq!(contract["network"]["consent"], "required", "{inspected}");
    assert_eq!(contract["data"]["writable"], false, "{inspected}");
    let through = rpc(
        &d,
        &guest,
        "tool.call",
        json!({"name": "arti_inspect", "arguments": {"app": "main:apps/w"}}),
    );
    assert!(
        !through.to_string().contains("\"consent\":\"granted\""),
        "{through}"
    );
    assert_eq!(
        s.text("state/consents.json"),
        consents,
        "a device's guest writes nothing of the Mac's consents"
    );
}

#[test]
fn a_device_closes_only_the_guests_it_opened() {
    let s = Scratch::new();
    s.file("root/apps/w/app.html", "<!doctype html><p>w</p>");
    let d = s.dispatcher();
    let phone = device(&s, &d);
    let shell = Principal::shell();
    let mac = rpc(&d, &shell, "guest.open", json!({"ref": "main:apps/w"}));
    let mac = Principal::guest(mac["result"]["instance"].as_str().unwrap());
    let closed = rpc(&d, &phone, "guest.close", json!({"instance": mac.id}));
    assert!(closed["result"].is_object(), "{closed}");
    assert!(d.knows(&mac), "the shell's guest stays open");
    let mine = rpc(&d, &phone, "guest.open", json!({"ref": "main:apps/w"}));
    let mine = Principal::guest(mine["result"]["instance"].as_str().unwrap());
    rpc(&d, &phone, "guest.close", json!({"instance": mine.id}));
    assert!(!d.knows(&mine), "its own closes");
}

#[test]
fn a_device_keeps_at_most_device_guests_max_open() {
    let s = Scratch::new();
    s.file("root/apps/w/app.html", "<!doctype html><p>w</p>");
    let d = s.dispatcher();
    let phone = device(&s, &d);
    let open = || rpc(&d, &phone, "guest.open", json!({"ref": "main:apps/w"}));
    let mut opened = Vec::new();
    for _ in 0..limits::DEVICE_GUESTS_MAX {
        let one = open();
        opened.push(one["result"]["instance"].as_str().unwrap().to_owned());
    }
    let past = open();
    assert_eq!(reason(&past), "busy", "{past}");
    rpc(
        &d,
        &phone,
        "guest.close",
        json!({"instance": opened.pop().unwrap()}),
    );
    let again = open();
    assert!(again["result"]["instance"].is_string(), "{again}");
    let shell = rpc(
        &d,
        &Principal::shell(),
        "guest.open",
        json!({"ref": "main:apps/w"}),
    );
    assert!(shell["result"]["instance"].is_string(), "the shell's own");
}

#[test]
fn ending_a_device_ends_its_guests_and_what_it_holds() {
    let s = Scratch::new();
    s.file("root/apps/w/app.html", "<!doctype html><p>w</p>");
    let d = s.dispatcher();
    let phone = device(&s, &d);
    let mine = rpc(&d, &phone, "guest.open", json!({"ref": "main:apps/w"}));
    let mine = Principal::guest(mine["result"]["instance"].as_str().unwrap());
    let mac = rpc(
        &d,
        &Principal::shell(),
        "guest.open",
        json!({"ref": "main:apps/w"}),
    );
    let mac = Principal::guest(mac["result"]["instance"].as_str().unwrap());
    d.end(&phone);
    assert!(!d.knows(&phone) && !d.knows(&mine));
    assert!(d.knows(&mac), "the shell's guest stays open");
    let refused = rpc(
        &d,
        &phone,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    assert_eq!(reason(&refused), "forbidden", "{refused}");
}

#[test]
fn a_source_that_changes_ends_a_device_s_grants_on_it() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let d = s.dispatcher();
    let phone = device(&s, &d);
    d.drop_source_from_guests(&SourceId::main());
    let refused = rpc(
        &d,
        &phone,
        "file.read",
        json!({"ref": "main:notes/hello.md"}),
    );
    assert_eq!(reason(&refused), "forbidden", "{refused}");
}

/// The device `one` names, given `apps` and, with `documents`, documents.
fn writer(s: &Scratch, d: &Dispatcher, apps: &[&str], documents: bool) -> Principal {
    let mut file = one(true);
    file["devices"][0]["apps"] = json!(apps);
    file["devices"][0]["documents"] = json!(documents);
    let read = settings(s, d, &file);
    let record = read.authenticate(SECRET).expect("its secret");
    d.mint_device(&Ctx::background(), record)
}

/// Two apps, `w` and `x`, each with its data, and a note.
fn two_apps(s: &Scratch) {
    for app in ["w", "x"] {
        s.file(
            &format!("root/apps/{app}/app.html"),
            "<!doctype html><p>app</p>",
        );
        s.file(&format!("root/apps/{app}/data/state.json"), "{\"n\":0}");
    }
    s.file("root/notes/hello.md", "hello\n");
}

/// The history entry of the write that made `written`, a reply to
/// `file.write` or `file.create` of `target`, as the shell lists it.
fn entry_of(d: &Dispatcher, target: &str, written: &Value) -> Value {
    let after = &written["result"]["revision"];
    assert!(after.is_string(), "written: {written}");
    let listed = rpc(
        d,
        &Principal::shell(),
        "history.list",
        json!({"ref": target}),
    );
    listed["result"]["entries"]
        .as_array()
        .and_then(|entries| entries.iter().find(|e| &e["after"] == after))
        .cloned()
        .unwrap_or_else(|| panic!("an entry after {after}: {listed}"))
}

fn revision(d: &Dispatcher, who: &Principal, target: &str) -> Value {
    rpc(d, who, "file.read", json!({"ref": target}))["result"]["revision"].clone()
}

#[test]
fn a_device_writes_the_data_of_the_apps_it_was_given_and_history_names_it() {
    let s = Scratch::new();
    let d = s.dispatcher();
    two_apps(&s);
    let phone = writer(&s, &d, &["main:apps/w"], false);
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    assert_eq!(
        hello["result"]["device"],
        json!({"id": ID, "name": "Test phone", "apps": ["main:apps/w"], "documents": false}),
        "{hello}"
    );
    let state = "main:apps/w/data/state.json";
    let base = revision(&d, &phone, state);
    let saved = rpc(
        &d,
        &phone,
        "file.write",
        json!({"ref": state, "content": "{\"n\":1}", "baseRevision": base}),
    );
    let entry = entry_of(&d, state, &saved);
    assert_eq!(
        (&entry["op"], &entry["principal"], &entry["by"]),
        (&json!("write"), &json!("device"), &json!("Test phone")),
        "{entry}"
    );
    let stale = rpc(
        &d,
        &phone,
        "file.write",
        json!({"ref": state, "content": "{\"n\":2}", "baseRevision": base}),
    );
    assert_eq!(reason(&stale), "conflict", "{stale}");
    assert_eq!(
        s.text("root/apps/w/data/state.json").as_deref(),
        Some("{\"n\":1}")
    );
    let made = rpc(
        &d,
        &phone,
        "file.create",
        json!({"ref": "main:apps/w/data/days/one.json", "content": "{}"}),
    );
    assert!(made["result"]["revision"].is_string(), "{made}");
    let html = revision(&d, &phone, "main:apps/w/app.html");
    let other = revision(&d, &phone, "main:apps/x/data/state.json");
    for (method, params) in [
        (
            "file.write",
            json!({"ref": "main:apps/x/data/state.json", "content": "{}", "baseRevision": other}),
        ),
        (
            "file.write",
            json!({"ref": "main:apps/w/app.html", "content": "x", "baseRevision": html}),
        ),
        (
            "file.create",
            json!({"ref": "main:apps/w/other.html", "content": "x"}),
        ),
        (
            "file.create",
            json!({"ref": "main:notes/new.md", "content": "x"}),
        ),
        (
            "file.delete",
            json!({"ref": "main:apps/w/data/days/one.json", "baseRevision": made["result"]["revision"]}),
        ),
    ] {
        let refused = rpc(&d, &phone, method, params.clone());
        assert_eq!(
            reason(&refused),
            "forbidden",
            "{method} {params}: {refused}"
        );
    }
    assert!(s.exists("root/apps/w/data/days/one.json"));
    let state_of = rpc(&d, &phone, "app.state", json!({"ref": "main:apps/w"}));
    assert_eq!(state_of["result"]["writable"], true, "{state_of}");
    let not = rpc(&d, &phone, "app.state", json!({"ref": "main:apps/x"}));
    assert_eq!(not["result"]["writable"], false, "{not}");
}

#[test]
fn a_device_s_guest_saves_what_the_device_was_given_and_history_names_the_device() {
    let s = Scratch::new();
    let d = s.dispatcher();
    two_apps(&s);
    let phone = writer(&s, &d, &["main:apps/w"], false);
    let opened = rpc(&d, &phone, "guest.open", json!({"ref": "main:apps/w"}));
    assert_eq!(
        opened["result"]["contract"]["data"]["writable"], true,
        "{opened}"
    );
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let state = "main:apps/w/data/state.json";
    let base = revision(&d, &guest, state);
    let saved = rpc(
        &d,
        &guest,
        "file.write",
        json!({"ref": state, "content": "{\"n\":1}", "baseRevision": base}),
    );
    let entry = entry_of(&d, state, &saved);
    assert_eq!(
        (&entry["principal"], &entry["by"]),
        (&json!("guest"), &json!("Test phone")),
        "{entry}"
    );
    let made = rpc(
        &d,
        &guest,
        "file.create",
        json!({"ref": "main:apps/w/data/days/one.json", "content": "{}"}),
    );
    assert!(made["result"]["revision"].is_string(), "{made}");
    let x = rpc(&d, &phone, "guest.open", json!({"ref": "main:apps/x"}));
    assert_eq!(x["result"]["contract"]["data"]["writable"], false, "{x}");
    let mac = rpc(
        &d,
        &Principal::shell(),
        "guest.open",
        json!({"ref": "main:apps/w"}),
    );
    let theirs = Principal::guest(mac["result"]["instance"].as_str().unwrap());
    let base = revision(&d, &theirs, state);
    let mine = rpc(
        &d,
        &theirs,
        "file.write",
        json!({"ref": state, "content": "{\"n\":2}", "baseRevision": base}),
    );
    let entry = entry_of(&d, state, &mine);
    assert_eq!(entry["principal"], "guest", "{entry}");
    assert!(entry.get("by").is_none(), "the Mac's own guest: {entry}");
}

/// A device's documents are Markdown and text files outside every app's
/// folder and agent's folder; a folder whose valid manifest only names it
/// is open to them, and one whose manifest names an entry not there yet
/// is left out with all below it, as an app's folder is
/// (`spec/capabilities.md` §2).
#[test]
fn documents_are_markdown_and_text_outside_every_app_folder() {
    let s = Scratch::new();
    two_apps(&s);
    s.file("root/apps/w/README.md", "w\n");
    s.file("root/projects/site/app.html", "<!doctype html><p>site</p>");
    s.file("root/projects/site/notes.md", "site\n");
    s.file("root/projects/plan.md", "plan\n");
    s.file("root/apps/broken/arti.json", "{ not a manifest");
    s.file("root/apps/broken/readme.md", "broken\n");
    s.file("root/AGENTS.md", "how to work here\n");
    s.file(
        "root/agents/lab/arti.json",
        r#"{"arti": 2, "agent": {"fills": ["main:apps/w/data"]}}"#,
    );
    s.file(
        "root/journal/arti.json",
        r#"{"arti": 2, "name": "Journal"}"#,
    );
    s.file("root/journal/today.md", "today\n");
    s.file(
        "root/pending/arti.json",
        r#"{"arti": 2, "entry": "page.html"}"#,
    );
    s.file("root/pending/today.md", "today\n");
    s.file("root/pending/data/today.md", "today\n");
    s.file("root/agents/lab/prompt.md", "run the lab\n");
    let d = two_sources(&s);
    let phone = writer(&s, &d, &[], true);
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    assert_eq!(hello["result"]["device"]["documents"], true, "{hello}");
    let note = "main:notes/hello.md";
    let base = revision(&d, &phone, note);
    let saved = rpc(
        &d,
        &phone,
        "file.write",
        json!({"ref": note, "content": "changed\n", "baseRevision": base}),
    );
    assert_eq!(entry_of(&d, note, &saved)["by"], "Test phone");
    for made in [
        "main:notes/new.md",
        "main:notes/todo.txt",
        "main:projects/next.markdown",
    ] {
        let answer = rpc(
            &d,
            &phone,
            "file.create",
            json!({"ref": made, "content": "x\n"}),
        );
        assert!(answer["result"]["revision"].is_string(), "{made}: {answer}");
    }
    let journal = revision(&d, &phone, "main:journal/today.md");
    let named = rpc(
        &d,
        &phone,
        "file.write",
        json!({"ref": "main:journal/today.md", "content": "t\n", "baseRevision": journal}),
    );
    assert!(
        named["result"]["revision"].is_string(),
        "a folder a manifest only names: {named}"
    );
    let pending = |r: &str| {
        rpc(
            &d,
            &phone,
            "file.write",
            json!({"ref": r, "content": "t\n", "baseRevision": journal}),
        )
    };
    let code = pending("main:pending/today.md");
    assert_eq!(
        reason(&code),
        "forbidden",
        "a folder whose manifest names an entry not there yet: {code}"
    );
    let data = pending("main:pending/data/today.md");
    assert_eq!(
        reason(&data),
        "forbidden",
        "left out at the mint with all below it, as an app's folder: {data}"
    );
    let plan = revision(&d, &phone, "main:projects/plan.md");
    assert!(
        rpc(
            &d,
            &phone,
            "file.write",
            json!({"ref": "main:projects/plan.md", "content": "p\n", "baseRevision": plan})
        )["result"]["revision"]
            .is_string(),
        "a Markdown file beside an app's folder"
    );
    let readme = revision(&d, &phone, "main:apps/w/README.md");
    let site = revision(&d, &phone, "main:projects/site/notes.md");
    // The device cannot read it, so a revision of the right shape.
    let far = json!(format!("sha256:{}", "0".repeat(64)));
    let broken = revision(&d, &phone, "main:apps/broken/readme.md");
    let agents = revision(&d, &phone, "main:AGENTS.md");
    let prompt = revision(&d, &phone, "main:agents/lab/prompt.md");
    for (method, params) in [
        (
            "file.write",
            json!({"ref": "main:apps/w/README.md", "content": "x", "baseRevision": readme}),
        ),
        (
            "file.write",
            json!({"ref": "main:projects/site/notes.md", "content": "x", "baseRevision": site}),
        ),
        (
            "file.create",
            json!({"ref": "main:apps/w/data/new.md", "content": "x"}),
        ),
        (
            "file.write",
            json!({"ref": "main:apps/broken/readme.md", "content": "x", "baseRevision": broken}),
        ),
        (
            "file.write",
            json!({"ref": "main:AGENTS.md", "content": "x", "baseRevision": agents}),
        ),
        (
            "file.write",
            json!({"ref": "main:agents/lab/prompt.md", "content": "x", "baseRevision": prompt}),
        ),
        (
            "file.create",
            json!({"ref": "main:notes/Claude.md", "content": "x"}),
        ),
        // What agents read as their instructions, by name, at any depth,
        // and anything at the workspace's top, where they start.
        (
            "file.create",
            json!({"ref": "main:notes/GEMINI.md", "content": "x"}),
        ),
        (
            "file.create",
            json!({"ref": "main:projects/agent.md", "content": "x"}),
        ),
        (
            "file.create",
            json!({"ref": "main:notes/CLAUDE.local.md", "content": "x"}),
        ),
        (
            "file.create",
            json!({"ref": "main:todo.txt", "content": "x"}),
        ),
        (
            "file.create",
            json!({"ref": "main:README.md", "content": "x"}),
        ),
        (
            "file.create",
            json!({"ref": "main:notes/data.json", "content": "{}"}),
        ),
        (
            "file.create",
            json!({"ref": "main:notes/page.html", "content": "x"}),
        ),
        (
            "file.create",
            json!({"ref": "main:arti.json", "content": "{}"}),
        ),
        (
            "file.write",
            json!({"ref": "notes:far.md", "content": "x", "baseRevision": far}),
        ),
    ] {
        let refused = rpc(&d, &phone, method, params.clone());
        assert_eq!(
            reason(&refused),
            "forbidden",
            "{method} {params}: {refused}"
        );
    }
    let deeper = rpc(
        &d,
        &phone,
        "file.create",
        json!({"ref": "main:notes/new/one.md", "content": "x"}),
    );
    assert!(deeper.get("error").is_some(), "never a folder: {deeper}");
    assert!(!s.exists("root/notes/new"), "no folder made");
    let without = writer(&s, &d, &[], false);
    let refused = rpc(
        &d,
        &without,
        "file.create",
        json!({"ref": "main:notes/other.md", "content": "x"}),
    );
    assert_eq!(
        reason(&refused),
        "forbidden",
        "without documents: {refused}"
    );
}

#[test]
fn documents_are_not_granted_when_the_walk_cannot_see_every_app() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let mut folder = String::from("root");
    for level in 0..limits::as_usize::SCAN_MAX_DEPTH {
        folder.push_str(&format!("/{level}"));
    }
    s.file(&format!("{folder}/app.html"), "<!doctype html><p>deep</p>");
    s.file(&format!("{folder}/notes.md"), "deep\n");
    let d = s.dispatcher();
    let phone = writer(&s, &d, &[], true);
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    assert_eq!(
        hello["result"]["device"]["documents"], false,
        "it is told what it holds: {hello}"
    );
    let refused = rpc(
        &d,
        &phone,
        "file.create",
        json!({"ref": "main:notes/new.md", "content": "x"}),
    );
    assert_eq!(reason(&refused), "forbidden", "{refused}");
}

/// A device's documents grant makes no file in or below a folder whose
/// manifest is there and not valid, though the folder was a plain one
/// when the grant was given: the walk cannot tell what that manifest
/// names as its entry, and the refusal says so.
#[test]
fn documents_are_not_made_below_a_manifest_that_is_not_valid() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    s.file(
        "root/journal/arti.json",
        r#"{"arti": 2, "name": "Journal"}"#,
    );
    s.file("root/journal/today.md", "today\n");
    let d = s.dispatcher();
    let phone = writer(&s, &d, &[], true);
    let create = |r: &str| {
        rpc(
            &d,
            &phone,
            "file.create",
            json!({"ref": r, "content": "x\n"}),
        )
    };
    assert!(
        create("main:journal/plan.md")["result"]["revision"].is_string(),
        "a folder a valid manifest only names"
    );
    s.file("root/journal/arti.json", "{ not a manifest");
    let refused = create("main:journal/next.md");
    assert_eq!(reason(&refused), "forbidden", "{refused}");
    assert_eq!(
        refused["error"]["data"]["detail"], "entry_unknown",
        "{refused}"
    );
    assert!(create("main:notes/new.md")["result"]["revision"].is_string());
}

/// `core.hello` tells a device what it was given, not what its record
/// names: an app its record names that is not an app now, or that is no
/// longer there, is not among the apps it may write.
#[test]
fn core_hello_tells_a_device_only_the_apps_it_was_given() {
    let s = Scratch::new();
    let d = s.dispatcher();
    two_apps(&s);
    s.file("root/apps/gone/data/state.json", "{}");
    let phone = writer(
        &s,
        &d,
        &[
            "main:apps/w",
            "main:apps/gone",
            "main:apps/none",
            "main:notes",
        ],
        false,
    );
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    assert_eq!(
        hello["result"]["device"]["apps"],
        json!(["main:apps/w"]),
        "{hello}"
    );
    let refused = rpc(
        &d,
        &phone,
        "file.create",
        json!({"ref": "main:apps/gone/data/new.json", "content": "{}"}),
    );
    assert_eq!(reason(&refused), "forbidden", "{refused}");
}

/// Another process — the desktop's helper — changed `sources.json` since
/// this core last read it: a device minted now holds its grants in the
/// folder `main` is now, and keeps them at its first request.
#[test]
fn a_device_minted_after_sources_json_changed_holds_its_grants_in_the_folder_main_is_now() {
    let s = Scratch::new();
    s.file("root/a.md", "old\n");
    s.file("other/apps/w/app.html", "<p>w</p>");
    s.file("other/apps/w/data/state.json", "{}");
    let d = s.machine(s.root_path());
    let shell = Principal::shell();
    let before = rpc(&d, &shell, "file.read", json!({"ref": "main:a.md"}));
    assert_eq!(before["result"]["content"], "old\n", "{before}");
    s.file(
        "state/sources.json",
        &json!({"version": 1, "main": s.path.join("other"), "sources": []}).to_string(),
    );
    write(
        &s,
        &json!({"version": 1, "on": true, "devices": [
            {"id": ID, "name": "Test phone", "secret": secret_digest(SECRET), "apps": ["main:apps/w"]}
        ]}),
    );
    let read = d.device_settings(&Ctx::background());
    let record = read.authenticate(SECRET).expect("its secret");
    let phone = d.mint_device(&Ctx::background(), record);
    let page = rpc(
        &d,
        &phone,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    assert_eq!(page["result"]["content"], "<p>w</p>", "{page}");
    let made = rpc(
        &d,
        &phone,
        "file.create",
        json!({"ref": "main:apps/w/data/new.json", "content": "{}"}),
    );
    assert!(made["result"]["revision"].is_string(), "{made}");
}

/// The Refs `history.list` gives `who` with `params`.
fn listed(d: &Dispatcher, who: &Principal, params: Value) -> Vec<String> {
    let listed = rpc(d, who, "history.list", params);
    listed["result"]["entries"]
        .as_array()
        .unwrap_or_else(|| panic!("entries: {listed}"))
        .iter()
        .map(|e| e["ref"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// `history.list` called by a device gives the records in `main` it may
/// read, chosen before `limit` counts them; nothing of another source,
/// and it restores nothing where it may not write (decision 40).
#[test]
fn a_device_lists_the_history_of_main_and_nothing_else() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let d = two_sources(&s);
    let shell = Principal::shell();
    let base = revision(&d, &shell, "main:notes/hello.md");
    rpc(
        &d,
        &shell,
        "file.write",
        json!({"ref": "main:notes/hello.md", "content": "hi\n", "baseRevision": base}),
    );
    for n in 0..3 {
        let created = rpc(
            &d,
            &shell,
            "file.create",
            json!({"ref": format!("notes:{n}.md"), "content": "far\n"}),
        );
        assert!(created["result"].is_object(), "{created}");
    }
    let phone = device(&s, &d);
    assert_eq!(
        listed(&d, &phone, json!({"limit": 1})),
        ["main:notes/hello.md"],
        "chosen before the limit"
    );
    let all = listed(&d, &phone, json!({}));
    assert!(
        !all.is_empty() && all.iter().all(|r| r.starts_with("main:")),
        "{all:?}"
    );
    assert_eq!(
        listed(&d, &phone, json!({"ref": "main:notes/hello.md"})),
        ["main:notes/hello.md"]
    );
    let refused = rpc(&d, &phone, "history.list", json!({"ref": "notes:0.md"}));
    assert_eq!(reason(&refused), "forbidden", "{refused}");
    let restore = rpc(
        &d,
        &phone,
        "history.restore",
        json!({"ref": "main:notes/hello.md", "revision": base}),
    );
    assert_eq!(reason(&restore), "forbidden", "{restore}");
}

/// A record made while `main` was another folder names a file the device
/// was never given: the shell still lists it, the device does not.
#[test]
fn a_device_lists_no_record_made_under_another_workspace_folder() {
    let s = Scratch::new();
    s.file("before/notes/old.md", "old\n");
    s.file("root/notes/new.md", "new\n");
    let over = |folder: &str| {
        on_fake_clock(Config {
            sources: vec![SourceConfig {
                id: "main".into(),
                root: s.path.join(folder),
            }],
            state: Some(s.path.join("state")),
            workspace: None,
        })
    };
    let before = over("before");
    let shell = Principal::shell();
    let base = revision(&before, &shell, "main:notes/old.md");
    rpc(
        &before,
        &shell,
        "file.write",
        json!({"ref": "main:notes/old.md", "content": "older\n", "baseRevision": base}),
    );
    let d = over("root");
    let base = revision(&d, &shell, "main:notes/new.md");
    rpc(
        &d,
        &shell,
        "file.write",
        json!({"ref": "main:notes/new.md", "content": "newer\n", "baseRevision": base}),
    );
    assert!(listed(&d, &shell, json!({})).contains(&"main:notes/old.md".to_owned()));
    let phone = device(&s, &d);
    assert_eq!(listed(&d, &phone, json!({})), ["main:notes/new.md"]);
    assert_eq!(
        listed(&d, &phone, json!({"ref": "main:notes/old.md"})),
        Vec::<String>::new()
    );
}

/// The device `one` names, given the mounted sources `sources` to read.
fn reader(s: &Scratch, d: &Dispatcher, sources: &[&str]) -> Principal {
    let mut file = one(true);
    file["devices"][0]["sources"] = json!(sources);
    let read = settings(s, d, &file);
    let record = read.authenticate(SECRET).expect("its secret");
    d.mint_device(&Ctx::background(), record)
}

/// The ids `source.list` gives `who`.
fn listed_sources(d: &Dispatcher, who: &Principal) -> Vec<String> {
    let listed = rpc(d, who, "source.list", json!({}));
    listed["result"]["sources"]
        .as_array()
        .unwrap_or_else(|| panic!("sources: {listed}"))
        .iter()
        .map(|s| s["id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// A mounted folder the user gave a device is read, listed, and watched
/// (decision 40), and nothing is written there: not by
/// the device, and not by the guest of an app it opens there, whose data
/// the device holds no grant on.
#[test]
fn a_device_reads_a_mounted_folder_it_was_given_and_writes_nothing_there() {
    let s = Scratch::new();
    s.file("notes/apps/w/app.html", "<!doctype html><p>w</p>");
    s.file("notes/apps/w/data/state.json", "{\"n\":0}");
    let d = two_sources(&s);
    let without = device(&s, &d);
    let far = json!({"ref": "notes:far.md"});
    let refused = rpc(&d, &without, "file.read", far.clone());
    assert_eq!(reason(&refused), "forbidden", "not given: {refused}");
    assert_eq!(listed_sources(&d, &without), ["main"]);

    let phone = reader(&s, &d, &["notes"]);
    let read = rpc(&d, &phone, "file.read", far);
    assert_eq!(read["result"]["content"], "far\n", "{read}");
    assert_eq!(listed_sources(&d, &phone), ["main", "notes"]);
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    assert_eq!(
        hello["result"]["device"],
        json!({"id": ID, "name": "Test phone", "apps": [], "documents": false}),
        "a folder to read is no write: {hello}"
    );
    let watched = rpc(&d, &phone, "watch.subscribe", json!({"dir": "notes:."}));
    assert!(watched["result"]["subscription"].is_string(), "{watched}");
    let write = rpc(
        &d,
        &phone,
        "file.write",
        json!({"ref": "notes:far.md", "content": "near\n", "baseRevision": read["result"]["revision"]}),
    );
    assert_eq!(reason(&write), "forbidden", "{write}");
    let create = rpc(
        &d,
        &phone,
        "file.create",
        json!({"ref": "notes:new.md", "content": "new\n"}),
    );
    assert_eq!(reason(&create), "forbidden", "{create}");
    assert_eq!(s.text("notes/far.md").as_deref(), Some("far\n"));
    assert_eq!(s.text("notes/new.md"), None);

    let opened = rpc(&d, &phone, "guest.open", json!({"ref": "notes:apps/w"}));
    assert_eq!(
        opened["result"]["contract"]["data"]["writable"], false,
        "{opened}"
    );
    let guest = Principal::guest(opened["result"]["instance"].as_str().expect("an instance"));
    let state = "notes:apps/w/data/state.json";
    let base = revision(&d, &guest, state);
    assert!(base.is_string(), "the guest reads its data: {base}");
    let saved = rpc(
        &d,
        &guest,
        "file.write",
        json!({"ref": state, "content": "{\"n\":1}", "baseRevision": base}),
    );
    assert_eq!(reason(&saved), "forbidden", "{saved}");
    let made = rpc(
        &d,
        &guest,
        "file.create",
        json!({"ref": "notes:apps/w/data/new.json", "content": "{}"}),
    );
    assert_eq!(reason(&made), "forbidden", "{made}");
    assert_eq!(
        s.text("notes/apps/w/data/state.json").as_deref(),
        Some("{\"n\":0}")
    );
    assert_eq!(s.text("notes/apps/w/data/new.json"), None);
}

/// A record gives a folder only while it is a mounted source whose root is
/// open and that does not touch machine state: an id that names no source
/// gives nothing, and neither does a folder that holds machine state or
/// lies in it, where a device would read what history keeps.
#[test]
fn a_record_gives_no_folder_that_is_gone_or_touches_machine_state() {
    let s = Scratch::new();
    s.dir("notes");
    s.file("notes/far.md", "far\n");
    // Machine state comes to lie in `all`, which holds no other source;
    // the settings this test writes at `state/` reach it there. No table
    // holds a source around machine state or another source, so `all` and
    // `kept` are given apart, and machine state and then `kept` are moved
    // into place on disk once the sources are open.
    s.file("all/far.md", "far\n");
    s.dir("apart/state");
    s.dir("history");
    s.symlink("state", s.path.join("apart/state"));
    let source = |id: &str, root: std::path::PathBuf| SourceConfig {
        id: id.into(),
        root,
    };
    let d = on_fake_clock(Config {
        sources: vec![
            source("main", s.root_path()),
            source("notes", s.path.join("notes")),
            source("all", s.path.join("all")),
            source("kept", s.path.join("history")),
            source("away", s.path.join("not-there")),
        ],
        state: Some(s.path.join("apart/state")),
        workspace: None,
    });
    std::fs::rename(s.path.join("apart/state"), s.path.join("all/state")).unwrap();
    std::fs::remove_file(s.path.join("state")).unwrap();
    s.symlink("state", s.path.join("all/state"));
    std::fs::rename(
        s.path.join("history"),
        s.path.join("all/state/history/kept"),
    )
    .unwrap();
    let folders: Vec<String> = d
        .device_folders(&d.snapshot())
        .read
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        folders,
        ["notes", "away"],
        "a folder that cannot be told yet may be named; none of it is given until it can"
    );
    let phone = reader(&s, &d, &["notes", "all", "kept", "away", "gone"]);
    assert_eq!(listed_sources(&d, &phone), ["main", "notes"]);
    for target in [
        "all:far.md",
        "all:state/devices.json",
        "kept:.",
        "away:far.md",
    ] {
        let read = rpc(&d, &phone, "catalog.list", json!({"ref": target}));
        let reads = rpc(&d, &phone, "file.read", json!({"ref": target}));
        assert_eq!(reason(&read), "forbidden", "{target}: {read}");
        assert_eq!(reason(&reads), "forbidden", "{target}: {reads}");
    }
    let unknown = rpc(&d, &phone, "file.read", json!({"ref": "gone:far.md"}));
    assert_eq!(reason(&unknown), "invalid_ref", "{unknown}");
}

/// The device `one` names, given `sources` to read and, of them,
/// `documents` to write documents in.
fn folder_writer(s: &Scratch, d: &Dispatcher, sources: &[&str], documents: &[&str]) -> Principal {
    let mut file = one(true);
    file["devices"][0]["sources"] = json!(sources);
    file["devices"][0]["documentSources"] = json!(documents);
    let read = settings(s, d, &file);
    let record = read.authenticate(SECRET).expect("its secret");
    d.mint_device(&Ctx::background(), record)
}

/// A dispatcher over `main` and two more sources, `notes` and `other`,
/// each with a document in a folder and one at its top, and `notes` with
/// an app, an agent's instructions, and a file that is no document.
fn folders_with_documents(s: &Scratch) -> Dispatcher {
    s.file("root/notes/hello.md", "hello\n");
    s.file("notes/journal/today.md", "today\n");
    s.file("notes/journal/AGENTS.md", "how to work here\n");
    s.file("notes/journal/data.json", "{}");
    s.file("notes/apps/w/app.html", "<!doctype html><p>w</p>");
    s.file("notes/apps/w/README.md", "w\n");
    s.file("notes/apps/w/data/state.json", "{\"n\":0}");
    s.file("other/journal/there.md", "there\n");
    let source = |id: &str, root: std::path::PathBuf| SourceConfig {
        id: id.into(),
        root,
    };
    let d = two_sources(s);
    drop(d);
    on_fake_clock(Config {
        sources: vec![
            source("main", s.root_path()),
            source("notes", s.path.join("notes")),
            source("other", s.path.join("other")),
        ],
        state: Some(s.path.join("state")),
        workspace: None,
    })
}

/// A device writes and creates Markdown and text files in a mounted folder
/// the user gave it documents in (decision 40), under
/// the workspace's own rules: never at the folder's top, in an app's
/// folder, an agent's instructions, another kind of file, or a delete;
/// and nowhere else, not in a folder it only reads, and not through a
/// guest it opens there.
#[test]
fn a_device_writes_documents_in_a_folder_it_was_given_them_in() {
    let s = Scratch::new();
    let d = folders_with_documents(&s);
    let phone = folder_writer(&s, &d, &["notes", "other"], &["notes"]);
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    assert_eq!(
        hello["result"]["device"],
        json!({"id": ID, "name": "Test phone", "apps": [], "documents": false,
            "documentSources": ["notes"]}),
        "{hello}"
    );
    let note = "notes:journal/today.md";
    let base = revision(&d, &phone, note);
    let saved = rpc(
        &d,
        &phone,
        "file.write",
        json!({"ref": note, "content": "changed\n", "baseRevision": base}),
    );
    assert_eq!(entry_of(&d, note, &saved)["by"], "Test phone");
    assert_eq!(
        s.text("notes/journal/today.md").as_deref(),
        Some("changed\n")
    );
    for made in ["notes:journal/new.md", "notes:journal/todo.txt"] {
        let answer = rpc(
            &d,
            &phone,
            "file.create",
            json!({"ref": made, "content": "x\n"}),
        );
        assert!(answer["result"]["revision"].is_string(), "{made}: {answer}");
    }
    let stale = rpc(
        &d,
        &phone,
        "file.write",
        json!({"ref": note, "content": "late\n", "baseRevision": base}),
    );
    assert_eq!(reason(&stale), "conflict", "a stale base: {stale}");

    for (target, why) in [
        ("notes:far.md", "at the folder's top"),
        ("notes:apps/w/README.md", "in an app's folder"),
        ("notes:journal/AGENTS.md", "an agent's instructions"),
        ("notes:journal/data.json", "not a document"),
        ("other:journal/there.md", "a folder it only reads"),
        (
            "main:notes/hello.md",
            "the workspace, without documents there",
        ),
    ] {
        let base = revision(&d, &phone, target);
        assert!(base.is_string(), "{why}: it reads {target}: {base}");
        let write = rpc(
            &d,
            &phone,
            "file.write",
            json!({"ref": target, "content": "x\n", "baseRevision": base}),
        );
        assert_eq!(reason(&write), "forbidden", "{why}: {write}");
    }
    for (target, why) in [
        ("notes:new.md", "at the folder's top"),
        ("notes:apps/w/data/new.md", "in an app's data"),
        ("notes:journal/CLAUDE.md", "an agent's instructions"),
        ("notes:journal/new.json", "not a document"),
        ("notes:journal/.hidden.md", "a hidden name"),
        ("other:journal/new.md", "a folder it only reads"),
        (
            "main:notes/new.md",
            "the workspace, without documents there",
        ),
    ] {
        let create = rpc(
            &d,
            &phone,
            "file.create",
            json!({"ref": target, "content": "x\n"}),
        );
        assert!(
            matches!(reason(&create), "forbidden" | "invalid_ref"),
            "{why}: {create}"
        );
    }
    let now = revision(&d, &phone, note);
    let deleted = rpc(
        &d,
        &phone,
        "file.delete",
        json!({"ref": note, "baseRevision": now}),
    );
    assert_eq!(reason(&deleted), "forbidden", "never a delete: {deleted}");
    assert_eq!(s.text("notes/far.md").as_deref(), Some("far\n"));
    assert_eq!(s.text("notes/new.md"), None);
    assert_eq!(s.text("other/journal/there.md").as_deref(), Some("there\n"));

    let opened = rpc(&d, &phone, "guest.open", json!({"ref": "notes:apps/w"}));
    assert_eq!(
        opened["result"]["contract"]["data"]["writable"], false,
        "{opened}"
    );
    let guest = Principal::guest(opened["result"]["instance"].as_str().expect("an instance"));
    let through = rpc(
        &d,
        &guest,
        "file.create",
        json!({"ref": "notes:journal/guest.md", "content": "x\n"}),
    );
    assert_eq!(reason(&through), "forbidden", "not its guest's: {through}");
    let state = "notes:apps/w/data/state.json";
    let base = revision(&d, &guest, state);
    let saved = rpc(
        &d,
        &guest,
        "file.write",
        json!({"ref": state, "content": "{\"n\":1}", "baseRevision": base}),
    );
    assert_eq!(reason(&saved), "forbidden", "{saved}");
}

/// Documents in a folder are given only where the device reads the folder
/// and a walk sees it whole: a record that names a folder for documents
/// and not to read gives nothing of it, and a folder with an app deeper
/// than a walk reaches is read and not written. The workspace's documents
/// are their own switch.
#[test]
fn documents_in_a_folder_need_the_folder_read_and_seen_whole() {
    let s = Scratch::new();
    let d = folders_with_documents(&s);
    let unread = folder_writer(&s, &d, &[], &["notes"]);
    let hello = rpc(&d, &unread, "core.hello", json!({}));
    assert!(
        hello["result"]["device"].get("documentSources").is_none(),
        "not named while it holds none: {hello}"
    );
    let read = rpc(&d, &unread, "file.read", json!({"ref": "notes:far.md"}));
    assert_eq!(reason(&read), "forbidden", "{read}");
    let made = rpc(
        &d,
        &unread,
        "file.create",
        json!({"ref": "notes:journal/new.md", "content": "x\n"}),
    );
    assert_eq!(reason(&made), "forbidden", "{made}");

    let mut file = one(true);
    file["devices"][0]["documents"] = json!(true);
    file["devices"][0]["sources"] = json!(["notes"]);
    file["devices"][0]["documentSources"] = json!(["notes", "other", "gone"]);
    let record = settings(&s, &d, &file);
    let both = d.mint_device(
        &Ctx::background(),
        record.authenticate(SECRET).expect("its secret"),
    );
    let hello = rpc(&d, &both, "core.hello", json!({}));
    assert_eq!(hello["result"]["device"]["documents"], true, "{hello}");
    assert_eq!(
        hello["result"]["device"]["documentSources"],
        json!(["notes"]),
        "only where it reads: {hello}"
    );
    for made in ["main:notes/new.md", "notes:journal/both.md"] {
        let answer = rpc(
            &d,
            &both,
            "file.create",
            json!({"ref": made, "content": "x\n"}),
        );
        assert!(answer["result"]["revision"].is_string(), "{made}: {answer}");
    }

    let mut folder = String::from("notes");
    for level in 0..limits::as_usize::SCAN_MAX_DEPTH {
        folder.push_str(&format!("/{level}"));
    }
    s.file(&format!("{folder}/app.html"), "<!doctype html><p>deep</p>");
    let deep = folder_writer(&s, &d, &["notes"], &["notes"]);
    let hello = rpc(&d, &deep, "core.hello", json!({}));
    assert!(
        hello["result"]["device"].get("documentSources").is_none(),
        "it is told what it holds: {hello}"
    );
    let read = rpc(&d, &deep, "file.read", json!({"ref": "notes:far.md"}));
    assert_eq!(read["result"]["content"], "far\n", "still read: {read}");
    let refused = rpc(
        &d,
        &deep,
        "file.create",
        json!({"ref": "notes:journal/late.md", "content": "x\n"}),
    );
    assert_eq!(reason(&refused), "forbidden", "{refused}");
}

/// A folder that holds the workspace or lies in it is read and given no
/// documents: through it a device would write the workspace's files past
/// the workspace's own switch — a file at the workspace's top, or one in
/// the app's folder the mounted folder lies in. No table holds such
/// folders (`spec/refs-and-storage.md` §1): folders given apart and moved
/// into one another on disk since are.
#[test]
fn documents_are_not_given_in_a_folder_that_touches_the_workspace() {
    let s = Scratch::new();
    s.file("ws/top.md", "top\n");
    s.file("ws/apps/w/app.html", "<!doctype html><p>w</p>");
    s.file("data/notes/a.md", "a\n");
    s.file("home/beside/b.md", "b\n");
    s.file("notes/journal/today.md", "today\n");
    let source = |id: &str, path: &str| SourceConfig {
        id: id.into(),
        root: s.path.join(path),
    };
    let d = on_fake_clock(Config {
        sources: vec![
            source("main", "ws"),
            source("home", "home"),
            source("data", "data"),
            source("notes", "notes"),
        ],
        state: Some(s.path.join("state")),
        workspace: None,
    });
    std::fs::rename(s.path.join("ws"), s.path.join("home/ws")).unwrap();
    std::fs::rename(s.path.join("data"), s.path.join("home/ws/apps/w/data")).unwrap();
    let folders = d.device_folders(&d.snapshot());
    let ids = |of: &[SourceId]| of.iter().map(ToString::to_string).collect::<Vec<String>>();
    assert_eq!(ids(&folders.read), ["home", "data", "notes"]);
    assert_eq!(ids(&folders.documents), ["notes"]);

    let all = ["home", "data", "notes"];
    let phone = folder_writer(&s, &d, &all, &all);
    let hello = rpc(&d, &phone, "core.hello", json!({}));
    assert_eq!(
        hello["result"]["device"]["documentSources"],
        json!(["notes"]),
        "{hello}"
    );
    for target in [
        "home:ws/top.md",
        "home:beside/b.md",
        "data:notes/a.md",
        "main:apps/w/data/notes/a.md",
    ] {
        let base = revision(&d, &phone, target);
        assert!(base.is_string(), "it reads {target}: {base}");
        let write = rpc(
            &d,
            &phone,
            "file.write",
            json!({"ref": target, "content": "x\n", "baseRevision": base}),
        );
        assert_eq!(reason(&write), "forbidden", "{target}: {write}");
    }
    let made = rpc(
        &d,
        &phone,
        "file.create",
        json!({"ref": "notes:journal/new.md", "content": "x\n"}),
    );
    assert!(made["result"]["revision"].is_string(), "{made}");
}

/// A device lists the history of a folder it was given as it lists the
/// workspace's, and nothing of a folder it was not given.
#[test]
fn a_device_lists_the_history_of_a_folder_it_was_given() {
    let s = Scratch::new();
    let d = two_sources(&s);
    let shell = Principal::shell();
    let made = rpc(
        &d,
        &shell,
        "file.create",
        json!({"ref": "notes:new.md", "content": "new\n"}),
    );
    assert!(made["result"]["revision"].is_string(), "{made}");
    let without = device(&s, &d);
    assert!(listed(&d, &without, json!({})).is_empty());
    let refused = rpc(&d, &without, "history.list", json!({"ref": "notes:new.md"}));
    assert_eq!(reason(&refused), "forbidden", "{refused}");
    let phone = reader(&s, &d, &["notes"]);
    assert_eq!(listed(&d, &phone, json!({})), ["notes:new.md"]);
    assert_eq!(
        listed(&d, &phone, json!({"ref": "notes:new.md"})),
        ["notes:new.md"]
    );
    let restore = rpc(
        &d,
        &phone,
        "history.restore",
        json!({"ref": "notes:new.md", "revision": made["result"]["revision"]}),
    );
    assert_eq!(reason(&restore), "forbidden", "{restore}");
}

/// A device names no run (`spec/refs-and-storage.md` §8): a run its
/// request's context carried is not kept with its write.
#[test]
fn a_device_s_write_names_no_run() {
    let s = Scratch::new();
    let d = s.dispatcher();
    two_apps(&s);
    let phone = writer(&s, &d, &["main:apps/w"], false);
    let state = "main:apps/w/data/state.json";
    let base = revision(&d, &phone, state);
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "file.write", "params": {"ref": state, "content": "{\"n\":1}", "baseRevision": base}});
    let ctx = Ctx::background().running("phone-run");
    let saved: Value =
        serde_json::from_str(d.call(&ctx, &phone, &request.to_string()).text().unwrap()).unwrap();
    let entry = entry_of(&d, state, &saved);
    assert_eq!(entry["principal"], "device", "{entry}");
    assert!(entry.get("run").is_none(), "{entry}");
}

/// A device plans the undo of a run over the files it may read, those of
/// `main`, and of no other source, each judged by its own capability; a
/// device that may write nothing undoes nothing (decision 54,
/// `spec/refs-and-storage.md` §8).
#[test]
fn a_device_plans_what_it_may_read_and_undoes_only_where_it_may_write() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let d = two_sources(&s);
    s.dir("notes/sub");
    let agent = d
        .mint_mcp(
            &Ctx::background(),
            "agent",
            &crate::rpc::McpGrants {
                read_all: true,
                create: vec!["main:notes".into(), "notes:sub".into()],
                ..crate::rpc::McpGrants::default()
            },
        )
        .unwrap();
    let ctx = Ctx::background().declaring("lab").running("night");
    for target in ["main:notes/new.md", "notes:sub/new.md"] {
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "file.create", "params": {"ref": target, "content": "new\n"}});
        let made: Value =
            serde_json::from_str(d.call(&ctx, &agent, &request.to_string()).text().unwrap())
                .unwrap();
        assert!(made.get("result").is_some(), "{target}: {made}");
    }
    let shell = rpc(
        &d,
        &Principal::shell(),
        "history.plan",
        json!({"run": "night"}),
    );
    assert_eq!(
        shell["result"]["files"].as_array().unwrap().len(),
        2,
        "{shell}"
    );
    let phone = device(&s, &d);
    let plan = rpc(&d, &phone, "history.plan", json!({"run": "night"}));
    let files = plan["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{plan}");
    assert_eq!(files[0]["ref"], "main:notes/new.md");
    assert_eq!(files[0]["state"], "refused", "no delete there: {plan}");
    assert_eq!(files[0]["error"]["op"], "delete", "{plan}");
    let named = rpc(
        &d,
        &phone,
        "history.plan",
        json!({"run": "night", "refs": ["notes:sub/new.md"]}),
    );
    assert_eq!(reason(&named), "forbidden", "{named}");
    for params in [
        json!({"run": "night"}),
        json!({"run": "night", "refs": ["main:notes/new.md"]}),
    ] {
        let undone = rpc(&d, &phone, "history.undo", params);
        assert_eq!(reason(&undone), "forbidden", "{undone}");
    }
    assert!(s.exists("root/notes/new.md"));
}

/// What `who` is answered for `method`, the call naming `run`.
fn in_run(d: &Dispatcher, who: &Principal, run: &str, method: &str, params: Value) -> Value {
    let request =
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string();
    let ctx = Ctx::background().running(run);
    serde_json::from_str(d.call(&ctx, who, &request).text().unwrap()).unwrap()
}

/// `spec/refs-and-storage.md` §10: a device lists and reads the proposals
/// for files it may read, accepts where it holds the proposal's op, and rejects where it
/// may write; an accept is its own write, which history names it for.
/// An accept is the accepter's own create: a device that accepts a file
/// a manifest names as its entry is refused it, as its own create is,
/// and nothing is written (decision 40; `spec/refs-and-storage.md` §10).
#[test]
fn a_device_accepts_no_entry_its_own_create_would_be_refused() {
    let s = Scratch::new();
    let d = two_sources(&s);
    two_apps(&s);
    // Its documents leave out the apps found when it is minted: `o` is
    // none yet.
    let phone = writer(&s, &d, &[], true);
    s.file("root/apps/o/app.html", "<p>o</p>");
    s.file(
        "root/apps/o/notes/arti.json",
        r#"{ "arti": 2, "entry": "index.md" }"#,
    );
    let scout = d
        .mint_mcp(
            &Ctx::background(),
            "x",
            &crate::rpc::McpGrants {
                agent: Some("scout".into()),
                apps: vec!["main:apps/o".into()],
                propose_code: vec!["main:apps/o".into()],
                ..crate::rpc::McpGrants::default()
            },
        )
        .unwrap();
    let entry = "main:apps/o/notes/index.md";
    let kept = rpc(
        &d,
        &scout,
        "file.create",
        json!({"ref": entry, "content": "# made"}),
    );
    let id = kept["result"]["proposal"]
        .as_str()
        .unwrap_or_else(|| panic!("a proposal: {kept}"))
        .to_owned();
    let own = rpc(
        &d,
        &phone,
        "file.create",
        json!({"ref": entry, "content": "x"}),
    );
    assert_eq!(own["error"]["data"]["reason"], "forbidden", "{own}");
    let accepted = rpc(&d, &phone, "proposals.accept", json!({"ids": [id]}));
    let answer = &accepted["result"]["proposals"][0];
    assert_eq!(answer["state"], "refused", "{accepted}");
    assert_eq!(answer["error"]["reason"], "forbidden", "{accepted}");
    assert_eq!(s.text("root/apps/o/notes/index.md"), None);
}

#[test]
fn a_device_answers_proposals_only_where_it_may() {
    let s = Scratch::new();
    let d = two_sources(&s);
    two_apps(&s);
    s.file("notes/apps/n/app.html", "<p>n</p>");
    s.file("notes/apps/n/data/state.json", "{\"n\":0}");
    let apps: Vec<String> = ["main:apps/w", "main:apps/x", "notes:apps/n"]
        .map(String::from)
        .to_vec();
    let scout = d
        .mint_mcp(
            &Ctx::background(),
            "x",
            &crate::rpc::McpGrants {
                agent: Some("scout".into()),
                apps: apps.clone(),
                propose_edit: apps,
                propose_code: vec!["main:apps/w".into()],
                ..crate::rpc::McpGrants::default()
            },
        )
        .unwrap();
    let state = revision_of_text("{\"n\":0}");
    let propose = |target: &str, content: &str, base: &str| -> String {
        let kept = in_run(
            &d,
            &scout,
            "r",
            "file.write",
            json!({"ref": target, "content": content, "baseRevision": base}),
        );
        kept["result"]["proposal"]
            .as_str()
            .unwrap_or_else(|| panic!("{target}: {kept}"))
            .to_owned()
    };
    let w = propose("main:apps/w/data/state.json", "{\"n\":1}", &state);
    let x = propose("main:apps/x/data/state.json", "{\"n\":1}", &state);
    let html = propose(
        "main:apps/w/app.html",
        "<p>new</p>",
        &revision_of_text("<!doctype html><p>app</p>"),
    );
    let far = propose("notes:apps/n/data/state.json", "{\"n\":1}", &state);
    let phone = writer(&s, &d, &["main:apps/w"], false);

    let list = rpc(&d, &phone, "proposals.list", json!({}));
    let mut seen: Vec<String> = list["result"]["proposals"]
        .as_array()
        .unwrap_or_else(|| panic!("{list}"))
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect();
    seen.sort();
    let mut readable = vec![w.clone(), x.clone(), html.clone()];
    readable.sort();
    assert_eq!(
        seen, readable,
        "the files it may read, and no other: {list}"
    );
    let read = rpc(&d, &phone, "proposals.read", json!({"id": x}));
    assert_eq!(read["result"]["content"], "{\"n\":1}", "{read}");
    let hidden = rpc(&d, &phone, "proposals.read", json!({"id": far}));
    assert_eq!(reason(&hidden), "not_found", "{hidden}");

    let done = rpc(
        &d,
        &phone,
        "proposals.accept",
        json!({"ids": [w, x, html, far]}),
    );
    let states: Vec<(&Value, &Value)> = done["result"]["proposals"]
        .as_array()
        .unwrap_or_else(|| panic!("{done}"))
        .iter()
        .map(|p| (&p["state"], &p["error"]["reason"]))
        .collect();
    assert_eq!(
        states,
        [
            (&json!("accepted"), &Value::Null),
            (&json!("refused"), &json!("forbidden")),
            (&json!("refused"), &json!("forbidden")),
            (&json!("gone"), &Value::Null),
        ],
        "{done}"
    );
    assert_eq!(
        s.text("root/apps/w/data/state.json").as_deref(),
        Some("{\"n\":1}")
    );
    assert_eq!(
        s.text("root/apps/x/data/state.json").as_deref(),
        Some("{\"n\":0}")
    );
    assert_eq!(
        s.text("notes/apps/n/data/state.json").as_deref(),
        Some("{\"n\":0}")
    );
    let listed = rpc(
        &d,
        &Principal::shell(),
        "history.list",
        json!({"ref": "main:apps/w/data/state.json"}),
    );
    let entry = &listed["result"]["entries"][0];
    assert_eq!(
        (
            &entry["principal"],
            &entry["by"],
            &entry["proposed"],
            &entry["run"]
        ),
        (
            &json!("device"),
            &json!("Test phone"),
            &json!("scout"),
            &json!("r")
        ),
        "{listed}"
    );

    // It rejects only for files it may write, and drops nothing otherwise.
    let refused = rpc(&d, &phone, "proposals.reject", json!({"ids": [x]}));
    assert_eq!(reason(&refused), "forbidden", "{refused}");
    let ignored = rpc(&d, &phone, "proposals.reject", json!({"ids": [far]}));
    assert_eq!(ignored["result"], json!({}), "not there for it: {ignored}");
    let shell = rpc(&d, &Principal::shell(), "proposals.list", json!({}));
    assert_eq!(
        shell["result"]["proposals"].as_array().map(Vec::len),
        Some(3),
        "x, the page, and the far one stay: {shell}"
    );

    // A record that cannot be read names no file it may read: it is not
    // shown one, nor may it remove one, which the shell may.
    s.file(
        "state/proposals/scout/0123456789abcdef.json",
        "{\"version\":2}",
    );
    let list = rpc(&d, &phone, "proposals.list", json!({}));
    assert_eq!(list["result"].get("unreadable"), None, "{list}");
    assert_eq!(list["result"]["truncated"], true, "{list}");
    let shell = rpc(&d, &Principal::shell(), "proposals.list", json!({}));
    let unread = shell["result"]["unreadable"][0]["id"].clone();
    assert!(unread.is_string(), "{shell}");
    let refused = rpc(&d, &phone, "proposals.reject", json!({"ids": [unread]}));
    assert_eq!(reason(&refused), "internal", "{refused}");
    assert!(
        s.text("state/proposals/scout/0123456789abcdef.json")
            .is_some()
    );
}

fn revision_of_text(text: &str) -> String {
    crate::store::Revision::of(text.as_bytes()).to_string()
}
