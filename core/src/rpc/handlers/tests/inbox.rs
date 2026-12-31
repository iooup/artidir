//! `inbox.send` and the `inbox` of `catalog.apps` (decision 52): the
//! names a file taken is given on a clock the test sets, its bytes, the
//! order of the refusals, who may send, and what the list says of it.

use super::*;
use crate::limits::INBOX_SEND_MAX_BYTES;

/// A test secret, never a real one.
const SECRET: &str = "00000000000000000000000000000000000000000000000000000000000000a3";

const DESK: &str = r#"{"arti": 2, "name": "Desk", "inbox": {"folder": "inbox", "ext": "txt", "desc": "A task, in a few words.\nOne a line."}}"#;

/// The time the fake clock gives, as a file taken is named.
const STAMP: &str = "20260928-000000";

/// `apps/desk`, which takes text in `data/inbox`; `apps/notes`, which
/// takes Markdown in `data/drafts`; `apps/plain`, which names no inbox;
/// and `apps/broken`, whose manifest names one and is ignored.
fn desks(s: &Scratch) {
    s.file("root/apps/desk/app.html", "<p>desk</p>");
    s.file("root/apps/desk/arti.json", DESK);
    s.file("root/apps/notes/app.html", "<p>notes</p>");
    s.file(
        "root/apps/notes/arti.json",
        r#"{"arti": 2, "inbox": {"folder": "drafts", "ext": "md"}}"#,
    );
    s.file("root/apps/plain/app.html", "<p>plain</p>");
    s.file("root/apps/plain/arti.json", r#"{"arti": 2}"#);
    s.file("root/apps/broken/app.html", "<p>broken</p>");
    s.file(
        "root/apps/broken/arti.json",
        r#"{"arti": 2, "inbox": {"folder": "inbox", "ext": "json"}}"#,
    );
    s.file("root/notes/today.md", "today\n");
}

fn send(to: &str, text: &str) -> Value {
    json!({"to": to, "text": text})
}

/// The device `Test phone`, given the apps `apps` and, with `documents`,
/// documents in its record, authenticated and minted as the listener
/// mints it.
fn phone(h: &Harness, apps: &[&str], documents: bool) -> Principal {
    let record = json!({"version": 1, "on": true, "port": 7790, "devices": [{
        "id": "d-00000000000000a3", "name": "Test phone",
        "secret": crate::rpc::secret_digest(SECRET),
        "apps": apps, "documents": documents
    }]});
    h.s.file("state/devices.json", &record.to_string());
    let settings = h.d.device_settings(&Ctx::background());
    let record = settings.authenticate(SECRET).expect("its own secret");
    h.d.mint_device(&Ctx::background(), record)
}

#[test]
fn a_send_is_one_file_word_for_word_named_by_the_time_and_the_first_free_suffix() {
    let h = Harness::with(desks);
    let text = "Buy milk\r\n\tand bread — كما هو\n";
    let mut made = Vec::new();
    for _ in 0..3 {
        made.push(h.ok("inbox.send", send("main:apps/desk", text)));
    }
    let names: Vec<&str> = made.iter().map(|m| m["ref"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            format!("main:apps/desk/data/inbox/{STAMP}.txt"),
            format!("main:apps/desk/data/inbox/{STAMP}-2.txt"),
            format!("main:apps/desk/data/inbox/{STAMP}-3.txt"),
        ]
    );
    for (sent, name) in made.iter().zip(["", "-2", "-3"]) {
        let rel = format!("root/apps/desk/data/inbox/{STAMP}{name}.txt");
        assert_eq!(h.s.text(&rel).as_deref(), Some(text), "word for word");
        assert_eq!(sent["revision"], revision_of(text));
    }
    // A name taken by a file nobody sent is skipped as one sent is.
    h.s.file(&format!("root/apps/notes/data/drafts/{STAMP}.md"), "mine");
    let note = h.ok("inbox.send", send("main:apps/notes", "# A draft"));
    assert_eq!(
        note["ref"],
        format!("main:apps/notes/data/drafts/{STAMP}-2.md")
    );
    assert_eq!(
        h.s.text(&format!("root/apps/notes/data/drafts/{STAMP}.md"))
            .as_deref(),
        Some("mine"),
        "never replaced"
    );
    let history = h.ok("history.list", json!({"ref": names[0]}));
    assert_eq!(history["entries"][0]["principal"], "shell", "{history}");
}

#[test]
fn a_send_is_refused_in_the_order_the_spec_gives() {
    let h = Harness::with(desks);
    let fails = |params: Value| h.fails("inbox.send", params);
    // An app that is not there, a folder that is no app, an app that names
    // no inbox, and one whose manifest is ignored: none takes anything.
    for to in [
        "main:apps/missing",
        "main:notes",
        "main:apps/plain",
        "main:apps/broken",
    ] {
        let (reason, data) = fails(send(to, "x"));
        assert_eq!((reason.as_str(), &data["ref"]), ("not_found", &json!(to)));
    }
    let (reason, _) = fails(send("main:apps/missing", ""));
    assert_eq!(reason, "not_found", "before the text is looked at");
    // Text above the bound, in bytes, whatever it holds.
    let over = usize::try_from(INBOX_SEND_MAX_BYTES).unwrap() + 1;
    let (reason, data) = fails(send("main:apps/desk", &"\u{0}".repeat(over)));
    assert_eq!(
        (reason.as_str(), &data["cap"]),
        ("too_large", &json!("InboxSendMaxBytes"))
    );
    let at_bound = "é".repeat(usize::try_from(INBOX_SEND_MAX_BYTES).unwrap() / 2);
    h.ok("inbox.send", send("main:apps/desk", &at_bound));
    for text in ["", "a\u{0}b", "\u{1b}[31mred", "a\u{7f}", "a\u{85}b"] {
        let (reason, data) = fails(send("main:apps/desk", text));
        assert_eq!(
            (reason.as_str(), &data["pointer"]),
            ("invalid_params", &json!("/text")),
            "{text:?}"
        );
    }
    // A way to the inbox that leads out of the app's `data/`.
    h.s.file("outside/keep.txt", "keep");
    h.s.symlink("root/apps/notes/data/drafts", h.s.path.join("outside"));
    let (reason, data) = fails(send("main:apps/notes", "x"));
    assert_eq!(
        (reason.as_str(), &data["detail"]),
        ("forbidden", &json!("link"))
    );
    let left = std::fs::read_dir(h.s.path.join("outside")).unwrap().count();
    assert_eq!(left, 1, "nothing written outside");
}

#[test]
fn a_device_sends_only_to_an_app_whose_data_it_may_write() {
    let h = Harness::with(desks);
    let given = phone(&h, &["main:apps/desk"], false);
    let sent = h
        .as_(
            &given,
            "inbox.send",
            send("main:apps/desk", "from the phone"),
        )
        .unwrap();
    let history = h.ok("history.list", json!({"ref": sent["ref"]}));
    assert_eq!(history["entries"][0]["principal"], "device", "{history}");
    assert_eq!(history["entries"][0]["by"], "Test phone", "{history}");
    let (reason, data) = h
        .as_(&given, "inbox.send", send("main:apps/notes", "x"))
        .unwrap_err();
    assert_eq!(
        (reason.as_str(), &data["ref"]),
        (
            "forbidden",
            &json!(format!("main:apps/notes/data/drafts/{STAMP}.md"))
        )
    );
    // Documents, and a folder that came to hold code after the device
    // connected: the documents grant still makes a document in its
    // `data/` (decision 40), and a send there is
    // refused, as the grant may not write that `data/` as a whole.
    h.s.dir("root/notes/late/data/inbox");
    let writer = phone(&h, &[], true);
    h.s.file("root/notes/late/app.html", "<p>late</p>");
    h.s.file(
        "root/notes/late/arti.json",
        r#"{"arti": 2, "inbox": {"folder": "inbox", "ext": "txt"}}"#,
    );
    h.as_(
        &writer,
        "file.create",
        json!({"ref": "main:notes/late/data/inbox/mine.txt", "content": "x"}),
    )
    .expect("a document in the data of a folder that holds code since");
    let (reason, data) = h
        .as_(&writer, "inbox.send", send("main:notes/late", "x"))
        .unwrap_err();
    assert_eq!(
        (reason.as_str(), &data["detail"]),
        ("forbidden", &json!("not_granted"))
    );
    assert!(
        h.s.text(&format!("root/notes/late/data/inbox/{STAMP}.txt"))
            .is_none()
    );
    // A caller that may not read the app is refused before anything is
    // said of the app.
    let stranger = Principal::device("d-00000000000000ff");
    let notes = Rel::parse("notes").unwrap();
    h.d.mint(Capability {
        principal: stranger.clone(),
        grants: vec![Grant::new(SourceId::main(), notes, OpSet::of(&[Op::Read]))],
        hosts: Vec::new(),
        agent: None,
    });
    for to in ["main:apps/desk", "main:apps/missing"] {
        let (reason, _) = h.as_(&stranger, "inbox.send", send(to, "x")).unwrap_err();
        assert_eq!(reason, "forbidden", "{to}");
    }
}

#[test]
fn only_the_shell_and_a_device_call_inbox_send() {
    let h = Harness::with(desks);
    let (guest, _) = open_guest(&h, "main:apps/desk");
    for who in [guest, Principal::mcp("agent"), Principal::cli()] {
        let (reason, _) = h
            .as_(&who, "inbox.send", send("main:apps/desk", "x"))
            .unwrap_err();
        assert_eq!(reason, "forbidden", "{who:?}");
    }
    assert!(
        h.s.text(&format!("root/apps/desk/data/inbox/{STAMP}.txt"))
            .is_none()
    );
}

#[test]
fn catalog_apps_says_where_an_app_takes_what_and_whether_the_caller_may_send() {
    let h = Harness::with(desks);
    let inbox_of = |who: &Principal, app: &str| -> Value {
        let listed = h.as_(who, "catalog.apps", json!({})).unwrap();
        listed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["ref"] == app)
            .unwrap_or_else(|| panic!("{app} in {listed}"))
            .get("inbox")
            .cloned()
            .unwrap_or(Value::Null)
    };
    let shell = Principal::shell();
    assert_eq!(
        inbox_of(&shell, "main:apps/desk"),
        json!({"ref": "main:apps/desk/data/inbox", "maySend": true,
               "desc": "A task, in a few words. One a line."})
    );
    assert_eq!(
        inbox_of(&shell, "main:apps/notes"),
        json!({"ref": "main:apps/notes/data/drafts", "maySend": true})
    );
    assert_eq!(inbox_of(&shell, "main:apps/plain"), Value::Null);
    assert_eq!(inbox_of(&shell, "main:apps/broken"), Value::Null);
    let given = phone(&h, &["main:apps/desk"], true);
    assert_eq!(inbox_of(&given, "main:apps/desk")["maySend"], true);
    assert_eq!(inbox_of(&given, "main:apps/notes")["maySend"], false);
    h.s.symlink("root/apps/desk/data/inbox", h.s.path.join("outside"));
    assert_eq!(
        inbox_of(&shell, "main:apps/desk")["maySend"],
        false,
        "a way out of data/"
    );
}

/// `spec/events.md` §3: a send is its sender's write, known to the watch
/// before its change, as `file.create`'s is: the app's page, watching its
/// inbox, hears it as `self`.
#[test]
fn a_send_is_heard_as_its_senders_own_write() {
    let mut h = Harness::with(|s| {
        desks(s);
        s.dir("root/apps/desk/data/inbox");
    });
    watch_by_hand(&mut h);
    let (desk, _) = open_guest(&h, "main:apps/desk");
    h.as_(
        &desk,
        "watch.subscribe",
        json!({"dir": "main:apps/desk/data/inbox"}),
    )
    .unwrap();
    let mut made = Value::Null;
    let heard = heard_at_each_change(&h, || {
        made = h.ok("inbox.send", send("main:apps/desk", "x"));
    });
    let file = made["ref"].as_str().unwrap();
    assert_eq!(heard, [told(&desk.id, &[file], "self")]);
}

/// `spec/capabilities.md` §1: a device's grant for an app is judged at the
/// write by a walk of the folders above the app. One whose manifest is
/// there and not valid could make the inbox an app's code, so the send is
/// refused `entry_unknown`, and `maySend` says so; the shell, whose grant
/// asks no walk, sends.
#[test]
fn a_folder_above_the_app_the_walk_cannot_judge_refuses_a_devices_send() {
    let h = Harness::with(|s| {
        desks(s);
        s.file("root/apps/arti.json", "{ not json");
    });
    let given = phone(&h, &["main:apps/desk"], false);
    let (reason, data) = h
        .as_(&given, "inbox.send", send("main:apps/desk", "x"))
        .unwrap_err();
    assert_eq!(
        (reason.as_str(), &data["detail"]),
        ("forbidden", &json!("entry_unknown")),
        "{data}"
    );
    let listed = h.as_(&given, "catalog.apps", json!({})).unwrap();
    let desk = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["ref"] == "main:apps/desk")
        .cloned()
        .unwrap();
    assert_eq!(desk["inbox"]["maySend"], false, "{desk}");
    h.ok("inbox.send", send("main:apps/desk", "x"));
}

/// What the disk refuses is refused as `file.create` refuses it: an inbox
/// folder that may be listed but not entered answers `unavailable`, never
/// a link out of `data/`, where the system refuses the folder itself
/// (macOS), nor a `data/` full of names it could not look up, where it
/// refuses each name (Linux).
#[test]
fn a_folder_the_system_will_not_enter_is_refused_as_file_create_refuses_it() {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::with(|s| {
        desks(s);
        s.dir("root/apps/desk/data/inbox");
    });
    let inbox = h.s.root_path().join("apps/desk/data/inbox");
    std::fs::set_permissions(&inbox, std::fs::Permissions::from_mode(0o644)).unwrap();
    let sent = h.fails("inbox.send", send("main:apps/desk", "x"));
    let created = h.fails(
        "file.create",
        json!({"ref": format!("main:apps/desk/data/inbox/{STAMP}.txt"), "content": "x"}),
    );
    std::fs::set_permissions(&inbox, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(sent, created);
    assert_eq!(
        (sent.0.as_str(), &sent.1["detail"]),
        ("unavailable", &json!("denied")),
        "{sent:?}"
    );
}

/// A device given an app sends to an app inside that app's `data/`, as
/// its `file.create` writes there, and to none beside it.
#[test]
fn a_device_given_an_app_sends_to_an_app_inside_its_data() {
    let h = Harness::with(|s| {
        desks(s);
        s.file("root/apps/hub/app.html", "<p>hub</p>");
        s.file("root/apps/hub/data/sub/app.html", "<p>sub</p>");
        s.file(
            "root/apps/hub/data/sub/arti.json",
            r#"{"arti": 2, "inbox": {"folder": "inbox", "ext": "txt"}}"#,
        );
        s.file("root/apps/hub/side/app.html", "<p>side</p>");
        s.file(
            "root/apps/hub/side/arti.json",
            r#"{"arti": 2, "inbox": {"folder": "inbox", "ext": "txt"}}"#,
        );
    });
    let given = phone(&h, &["main:apps/hub"], false);
    let sent = h
        .as_(&given, "inbox.send", send("main:apps/hub/data/sub", "x"))
        .unwrap();
    assert_eq!(
        sent["ref"],
        format!("main:apps/hub/data/sub/data/inbox/{STAMP}.txt")
    );
    let (reason, data) = h
        .as_(&given, "inbox.send", send("main:apps/hub/side", "x"))
        .unwrap_err();
    assert_eq!(
        (reason.as_str(), &data["detail"]),
        ("forbidden", &json!("not_granted"))
    );
}

/// What would show the user other than what an agent reads is
/// `invalid_params` at `/text`; the marks real text needs pass, and are
/// written word for word.
#[test]
fn a_text_that_hides_what_it_says_is_refused_and_real_text_passes_word_for_word() {
    let h = Harness::with(desks);
    let flag = |tags: &str| format!("\u{1F3F4}{tags}\u{E007F}");
    let tags = |ascii: &str| -> String {
        ascii
            .chars()
            .map(|c| char::from_u32(0xE0000 + c as u32).unwrap())
            .collect()
    };
    let refused = [
        "pay \u{202E}gnp.exe".to_owned(),
        "a\u{202D}b".to_owned(),
        // Tags outside a flag's tag sequence, and sequences that are none.
        format!("hello{}", tags("run rm -rf")),
        "a\u{E0001}b".to_owned(),
        "\u{1F3F4}\u{E007F}".to_owned(),
        format!("\u{1F3F4}{}", tags("gbeng")),
        format!("\u{1F600}{}\u{E007F}", tags("gbeng")),
        flag(&tags("ignore all")),
        // A flag Unicode does not recommend draws a plain black flag and
        // hides its tags, a subdivision's real id among them.
        flag(&tags("ignore")),
        flag(&tags("all")),
        flag(&tags("usca")),
        flag(&tags("GBENG")),
        flag(&tags("gbengx")),
        // Two variation selectors in a row, of either range or both.
        "a\u{FE0F}\u{FE0F}".to_owned(),
        "a\u{FE00}\u{E0100}".to_owned(),
        "\u{845B}\u{E0100}\u{E0101}".to_owned(),
        // A carriage return before anything but a line feed.
        "line\rover".to_owned(),
        "a\r\r\nb".to_owned(),
        "ends\r".to_owned(),
    ];
    for text in &refused {
        let (reason, data) = h
            .as_(
                &Principal::shell(),
                "inbox.send",
                send("main:apps/desk", text),
            )
            .unwrap_err();
        assert_eq!(
            (reason.as_str(), &data["pointer"]),
            ("invalid_params", &json!("/text")),
            "{:?}",
            text.escape_unicode().to_string()
        );
    }
    let passes = [
        // Persian with a zero-width non-joiner, a right-to-left mark, and
        // isolates around a Latin word; an embedding and the Arabic mark.
        "می\u{200C}خواهم \u{2068}artidir\u{2069} را\u{200F}.\r\n".to_owned(),
        "\u{2066}abc\u{2069} \u{202B}عربي\u{202C} \u{061C}١٢".to_owned(),
        // An emoji ZWJ sequence, a heart with its selector, and the three
        // flags a tag sequence draws.
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{2764}\u{FE0F}".to_owned(),
        flag(&tags("gbeng")),
        format!("{}{}", flag(&tags("gbsct")), flag(&tags("gbwls"))),
        "\u{1F3F4} a black flag".to_owned(),
        // An ideographic variation sequence.
        "\u{845B}\u{E0100}城".to_owned(),
    ];
    for text in &passes {
        let sent = h.ok("inbox.send", send("main:apps/desk", text));
        let read = h.ok("file.read", json!({"ref": sent["ref"]}));
        assert_eq!(
            read["content"].as_str(),
            Some(text.as_str()),
            "{:?}",
            text.escape_unicode().to_string()
        );
        assert_eq!(sent["revision"], revision_of(text));
    }
}

/// An inbox folder that is itself an app takes a send as `file.create`
/// takes the file there, for the shell and for a device given the app,
/// and a documents grant, kept out of every app's code, neither.
#[test]
fn an_inbox_folder_that_is_an_app_takes_a_send_as_file_create_would() {
    let h = Harness::with(|s| {
        desks(s);
        s.file("root/apps/desk/data/inbox/app.html", "<p>inner</p>");
    });
    let given = phone(&h, &["main:apps/desk"], true);
    for (n, who) in [Principal::shell(), given].iter().enumerate() {
        let made = h
            .as_(who, "inbox.send", send("main:apps/desk", "x"))
            .unwrap();
        let rel = made["ref"].as_str().unwrap().trim_start_matches("main:");
        let created = h.as_(
            who,
            "file.create",
            json!({"ref": format!("main:{rel}.{n}.txt"), "content": "x"}),
        );
        assert!(created.is_ok(), "{created:?}");
    }
    let documents = phone(&h, &[], true);
    let (reason, data) = h
        .as_(&documents, "inbox.send", send("main:apps/desk", "x"))
        .unwrap_err();
    assert_eq!(
        (reason.as_str(), &data["detail"]),
        ("forbidden", &json!("not_granted"))
    );
}

/// An app at a mounted source's top takes a send in its own `data/`.
#[test]
fn an_app_at_a_sources_top_takes_a_send() {
    let s = Scratch::new();
    s.file("root/notes/a.md", "a\n");
    s.file("disk/app.html", "<p>disk</p>");
    s.file(
        "disk/arti.json",
        r#"{"arti": 2, "inbox": {"folder": "inbox", "ext": "md"}}"#,
    );
    s.file(
        "state/sources.json",
        &json!({"version": 1, "sources": [{"id": "disk", "root": s.path.join("disk")}]})
            .to_string(),
    );
    let d = machine(&s);
    let made = shell_call(&d, "inbox.send", send("disk:.", "# at the top\n"));
    let made = &made["result"]["ref"];
    let name = made.as_str().expect("sent").trim_start_matches("disk:");
    assert!(
        name.starts_with("data/inbox/") && name.ends_with(".md"),
        "{made}"
    );
    assert_eq!(
        s.text(&format!("disk/{name}")).as_deref(),
        Some("# at the top\n")
    );
}

/// A send to an app whose `data/` holds `DataMaxFiles` files is refused
/// as `file.create` is there, and makes nothing.
#[test]
fn a_full_data_folder_refuses_a_send_as_file_create_does() {
    let h = Harness::with(desks);
    for n in 0..crate::limits::as_usize::DATA_MAX_FILES {
        h.s.file(&format!("root/apps/desk/data/many/{n}.md"), "");
    }
    let (reason, data) = h
        .as_(
            &Principal::shell(),
            "inbox.send",
            send("main:apps/desk", "x"),
        )
        .unwrap_err();
    assert_eq!(
        (reason.as_str(), &data["cap"]),
        ("too_large", &json!("DataMaxFiles")),
        "{data}"
    );
    let created = h.fails(
        "file.create",
        json!({"ref": format!("main:apps/desk/data/inbox/{STAMP}.txt"), "content": "x"}),
    );
    assert_eq!((reason, data), created);
    assert!(!h.s.path.join("root/apps/desk/data/inbox").exists());
}

/// A device's name may carry selectors (`spec/cli.md` §2);
/// history keeps it as every writer's name is kept, without
/// what the rule that shows text writes out, the emoji's selector kept and
/// the one after a letter dropped, and a filter by the name the user gave
/// finds it.
#[test]
fn a_devices_name_with_a_selector_reaches_history_as_every_name_does() {
    let h = Harness::with(desks);
    let record = json!({"version": 1, "on": true, "port": 7790, "devices": [{
        "id": "d-00000000000000a3", "name": "Kitchen \u{2764}\u{fe0f} phone\u{fe0f}",
        "secret": crate::rpc::secret_digest(SECRET),
        "apps": ["main:apps/desk"], "documents": false
    }]});
    h.s.file("state/devices.json", &record.to_string());
    let settings = h.d.device_settings(&Ctx::background());
    let given = h.d.mint_device(
        &Ctx::background(),
        settings.authenticate(SECRET).expect("its own secret"),
    );
    let sent = h
        .as_(
            &given,
            "inbox.send",
            send("main:apps/desk", "from the kitchen"),
        )
        .unwrap();
    let history = h.ok("history.list", json!({"ref": sent["ref"]}));
    assert_eq!(
        history["entries"][0]["by"], "Kitchen \u{2764}\u{fe0f} phone",
        "{history}"
    );
    let by = h.ok(
        "history.list",
        json!({"by": "Kitchen \u{2764}\u{fe0f} phone\u{fe0f}"}),
    );
    assert_eq!(by["entries"][0]["ref"], sent["ref"], "{by}");
}
