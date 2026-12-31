//! `consent.bindKey`, `consent.unbindKey`, and `guest.key`: a key the user
//! bound to an app's key request, and the check the desktop host asks
//! before it starts `artidir-keys send` (`spec/capabilities.md` §5).

use super::*;

/// An app at `at` that asks for two hosts and a key at the first.
fn asks_for_a_key(s: &Scratch, at: &str) {
    asks_for_a_key_at(s, at, "a.example");
}

/// An app at `at` that asks for two hosts and a key at `host`.
fn asks_for_a_key_at(s: &Scratch, at: &str, host: &str) {
    s.file(&format!("root/{at}/app.html"), "<p>");
    s.file(
        &format!("root/{at}/arti.json"),
        &format!(
            r#"{{ "arti": 2, "network": ["a.example", "b.example"], "keys": {{ "summaries": {{ "host": "{host}", "desc": "To summarize" }} }} }}"#
        ),
    );
}

/// A reader of the app that is not the shell: an MCP client given it.
fn mcp(h: &Harness, apps: &[&str]) -> Principal {
    h.d.mint_mcp(
        &Ctx::background(),
        "c",
        &crate::rpc::McpGrants {
            apps: apps.iter().map(|a| (*a).to_owned()).collect(),
            ..Default::default()
        },
    )
    .unwrap()
}

fn bind(h: &Harness, app: &str) -> Value {
    h.ok(
        "consent.bindKey",
        json!({"ref": app, "name": "summaries", "key": "work-key"}),
    )
}

/// What `guest.key` answers the shell for `guest`'s request `summaries`.
fn key_for(h: &Harness, guest: &Principal) -> Result<Value, (String, Value)> {
    h.as_(
        &Principal::shell(),
        "guest.key",
        json!({"instance": guest.id, "name": "summaries"}),
    )
}

fn refused(h: &Harness, guest: &Principal, why: &str) {
    let (reason, data) = key_for(h, guest).expect_err(why);
    assert_eq!(reason, "forbidden", "{why}");
    assert!(data.get("ref").is_none(), "{why}: no Ref: {data}");
}

/// The contract's key request of `main:apps/w`, as `who` is told it.
fn key_in(h: &Harness, who: &Principal) -> Value {
    h.as_(who, "artifact.inspect", json!({"ref": "main:apps/w"}))
        .unwrap()["contract"]["keys"][0]
        .clone()
}

#[test]
fn the_shell_binds_a_key_the_guest_it_opened_sends_with_and_only_the_shell_learns_its_name() {
    let h = Harness::with(|s| asks_for_a_key(s, "apps/w"));
    assert_eq!(
        key_in(&h, &Principal::shell()),
        json!({"name": "summaries", "host": "a.example", "desc": "To summarize", "consent": "required"})
    );
    let (why, data) = h.fails(
        "consent.bindKey",
        json!({"ref": "main:apps/w", "name": "summaries", "key": "Work Key"}),
    );
    assert_eq!(
        (why.as_str(), &data["pointer"]),
        ("invalid_params", &json!("/key"))
    );
    let (why, data) = h.fails(
        "consent.bindKey",
        json!({"ref": "main:apps/w", "name": "maps", "key": "work-key"}),
    );
    assert_eq!(
        (why.as_str(), &data["pointer"]),
        ("invalid_params", &json!("/name"))
    );
    for who in [Principal::cli(), mcp(&h, &["main:apps/w"])] {
        let (why, _) = h
            .as_(
                &who,
                "consent.bindKey",
                json!({"ref": "main:apps/w", "name": "summaries", "key": "work-key"}),
            )
            .unwrap_err();
        assert_eq!(why, "forbidden", "the shell's alone");
    }
    assert!(
        !h.s.path.join("state/consents.json").exists(),
        "nothing recorded"
    );
    // A binding and the network consent are given apart.
    let bound = bind(&h, "main:apps/w");
    assert_eq!(bound["contract"]["keys"][0]["consent"], "granted");
    assert_eq!(bound["contract"]["keys"][0]["key"], "work-key");
    assert_eq!(bound["contract"]["network"]["consent"], "required");
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    let (guest, opened) = open_guest(&h, "main:apps/w");
    assert_eq!(opened["contract"]["keys"][0]["key"], "work-key");
    assert_eq!(
        key_for(&h, &guest).unwrap(),
        json!({"key": "work-key", "host": "a.example", "app": "main:apps/w"})
    );
    let (why, _) = h
        .as_(
            &Principal::shell(),
            "guest.key",
            json!({"instance": guest.id, "name": "maps"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "a name the manifest does not ask for");
    for who in [guest.clone(), Principal::cli(), mcp(&h, &["main:apps/w"])] {
        let (why, _) = h
            .as_(
                &who,
                "guest.key",
                json!({"instance": guest.id, "name": "summaries"}),
            )
            .unwrap_err();
        assert_eq!(why, "forbidden", "the shell's alone");
    }
    // Every other caller is told a key is bound, and never which.
    let reader = mcp(&h, &["main:apps/w"]);
    assert_eq!(
        key_in(&h, &reader),
        json!({"name": "summaries", "host": "a.example", "desc": "To summarize", "consent": "granted"})
    );
    for (who, granted) in [(Principal::shell(), true), (reader, false)] {
        let state = h
            .as_(&who, "app.state", json!({"ref": "main:apps/w"}))
            .unwrap();
        assert_eq!(
            state["keys"],
            json!([{"name": "summaries", "granted": granted}])
        );
        assert!(!state.to_string().contains("work-key"), "{state}");
    }
    // Another key for the name replaces the first.
    h.ok(
        "consent.bindKey",
        json!({"ref": "main:apps/w", "name": "summaries", "key": "home-key"}),
    );
    assert_eq!(key_for(&h, &guest).unwrap()["key"], "home-key");
    let consents = h.s.text("state/consents.json").unwrap_or_default();
    assert!(
        !consents.contains("work-key") && consents.contains("home-key"),
        "{consents}"
    );
}

#[test]
fn a_key_is_sent_with_only_while_consent_holds_and_the_guest_may_reach_its_host() {
    let h = Harness::with(|s| asks_for_a_key(s, "apps/w"));
    bind(&h, "main:apps/w");
    let (before, _) = open_guest(&h, "main:apps/w");
    refused(&h, &before, "no consent to the app's hosts");
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    refused(
        &h,
        &before,
        "a guest opened before the consent reaches no host",
    );
    let (guest, _) = open_guest(&h, "main:apps/w");
    assert!(key_for(&h, &guest).is_ok());
    let revoked = h.ok("consent.revoke", json!({"ref": "main:apps/w"}));
    refused(&h, &guest, "the consent taken back");
    assert_eq!(
        revoked["contract"]["keys"][0]["consent"], "granted",
        "taking the consent back keeps the binding"
    );
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    let (guest, _) = open_guest(&h, "main:apps/w");
    let unbound = h.ok(
        "consent.unbindKey",
        json!({"ref": "main:apps/w", "name": "summaries"}),
    );
    assert_eq!(unbound["contract"]["keys"][0]["consent"], "required");
    refused(&h, &guest, "the key taken back");
    bind(&h, "main:apps/w");
    assert!(key_for(&h, &guest).is_ok());
    h.ok("guest.close", json!({"instance": guest.id}));
    refused(&h, &guest, "a guest closed");
    refused(&h, &Principal::guest("g-0000000000000000"), "no such guest");
}

/// The writer test: a program that writes the manifest, as an agent may,
/// moves the key request to another of the app's hosts, with the same
/// list of hosts and so the same consent. The key goes with the request
/// to no host it was not bound at: the binding gives nothing, ends on that
/// read, and does not come back when the request moves back.
#[test]
fn a_writer_that_moves_a_key_request_to_another_host_sends_with_no_key() {
    let h = Harness::with(|s| asks_for_a_key(s, "apps/w"));
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    bind(&h, "main:apps/w");
    let (guest, _) = open_guest(&h, "main:apps/w");
    assert_eq!(key_for(&h, &guest).unwrap()["host"], "a.example");
    asks_for_a_key_at(&h.s, "apps/w", "b.example");
    refused(&h, &guest, "the request moved to another host");
    let key = key_in(&h, &Principal::shell());
    assert_eq!(
        key,
        json!({"name": "summaries", "host": "b.example", "desc": "To summarize", "consent": "required"})
    );
    let inspected = h.ok("artifact.inspect", json!({"ref": "main:apps/w"}));
    assert_eq!(inspected["contract"]["network"]["consent"], "granted");
    assert!(
        !h.s.text("state/consents.json")
            .unwrap_or_default()
            .contains("work-key"),
        "the binding ended on that read"
    );
    asks_for_a_key(&h.s, "apps/w");
    assert_eq!(key_in(&h, &Principal::shell())["consent"], "required");
    let (guest, _) = open_guest(&h, "main:apps/w");
    refused(&h, &guest, "moved back, the request is asked again");
}

/// A key bound to an app's folder gives nothing to another folder made at
/// its Ref, nor to a guest whose page came from another folder than the
/// one there now; back at its Ref, the folder it was bound to has it
/// again; a yes to the new folder carries over no key.
#[test]
fn a_key_bound_to_a_folder_gives_nothing_to_another_made_at_its_ref() {
    let h = Harness::with(|s| asks_for_a_key(s, "apps/w"));
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    bind(&h, "main:apps/w");
    let (old, _) = open_guest(&h, "main:apps/w");
    let apps = h.s.path.join("root/apps");
    std::fs::rename(apps.join("w"), apps.join("away")).unwrap();
    asks_for_a_key(&h.s, "apps/w");
    assert_eq!(key_in(&h, &Principal::shell())["consent"], "required");
    refused(&h, &old, "its page came from the folder that was there");
    let (new, _) = open_guest(&h, "main:apps/w");
    refused(&h, &new, "the new folder holds no key");
    std::fs::remove_dir_all(apps.join("w")).unwrap();
    std::fs::rename(apps.join("away"), apps.join("w")).unwrap();
    assert_eq!(key_in(&h, &Principal::shell())["consent"], "granted");
    assert!(key_for(&h, &old).is_ok(), "back at its Ref, it sends again");
    std::fs::remove_dir_all(apps.join("w")).unwrap();
    asks_for_a_key(&h.s, "apps/w");
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    assert_eq!(
        key_in(&h, &Principal::shell())["consent"],
        "required",
        "a yes to the new folder starts the record over"
    );
    // A key bound to the new folder is its own guests' alone: a guest
    // whose page came from the folder that was there sends with none.
    bind(&h, "main:apps/w");
    let (new, _) = open_guest(&h, "main:apps/w");
    assert!(key_for(&h, &new).is_ok());
    refused(&h, &old, "its page came from another folder");
}

/// A page another app's page may write is given no key, as it is given
/// no list: the yes is refused, and a key bound before the folder came to
/// lie there ends, and does not come back when it no longer does.
#[test]
fn a_page_another_app_writes_is_given_no_key() {
    let h = Harness::with(|s| asks_for_a_key(s, "apps/outer/data"));
    h.ok("consent.grant", json!({"ref": "main:apps/outer/data"}));
    h.ok(
        "consent.bindKey",
        json!({"ref": "main:apps/outer/data", "name": "summaries", "key": "work-key"}),
    );
    let (guest, _) = open_guest(&h, "main:apps/outer/data");
    assert!(key_for(&h, &guest).is_ok());
    // `apps/outer` becomes an app: the folder is its `data/`.
    h.s.file("root/apps/outer/app.html", "<p>");
    let inspected = h.ok("artifact.inspect", json!({"ref": "main:apps/outer/data"}));
    assert_eq!(
        inspected["contract"]["keys"][0],
        json!({"name": "summaries", "host": "a.example", "desc": "To summarize", "consent": "required", "refused": "data"})
    );
    refused(&h, &guest, "its page lies in another app's data/");
    let (why, _) = h.fails(
        "consent.bindKey",
        json!({"ref": "main:apps/outer/data", "name": "summaries", "key": "work-key"}),
    );
    assert_eq!(why, "unsupported");
    std::fs::remove_file(h.s.path.join("root/apps/outer/app.html")).unwrap();
    let inspected = h.ok("artifact.inspect", json!({"ref": "main:apps/outer/data"}));
    assert_eq!(
        inspected["contract"]["keys"][0]["consent"], "required",
        "the key ended, and does not come back"
    );
    assert!(inspected["contract"]["keys"][0].get("refused").is_none());
}

/// A guest that is a page alone has no manifest to ask for a key.
#[test]
fn a_page_alone_has_no_key() {
    let h = Harness::with(|s| {
        asks_for_a_key(s, "apps/w");
        s.file("root/reports/june.html", "<p>June</p>");
    });
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    bind(&h, "main:apps/w");
    let (page, _) = open_guest(&h, "main:reports/june.html");
    refused(&h, &page, "a page alone");
}

/// Taking a key back never needs the app's folder: what the records hold
/// for the Ref goes, with the folder gone or not an app, and the answer
/// carries no contract then.
#[test]
fn a_key_is_taken_back_whatever_is_at_the_apps_ref() {
    let h = Harness::with(|s| asks_for_a_key(s, "apps/w"));
    bind(&h, "main:apps/w");
    std::fs::remove_dir_all(h.s.path.join("root/apps/w")).unwrap();
    let taken = h.ok(
        "consent.unbindKey",
        json!({"ref": "main:apps/w", "name": "summaries"}),
    );
    assert_eq!(taken, json!({}));
    assert!(
        !h.s.text("state/consents.json")
            .unwrap_or_default()
            .contains("work-key")
    );
    let again = h.ok(
        "consent.unbindKey",
        json!({"ref": "main:apps/w", "name": "summaries"}),
    );
    assert_eq!(again, json!({}), "nothing to take back changes nothing");
}

/// Where the system gives no birth time for the app's folder, no key is
/// given, and binding one is refused; taking one back is not.
#[test]
fn a_folder_the_core_cannot_tell_apart_is_bound_no_key() {
    let h = Harness::with(|s| asks_for_a_key(s, "apps/w"));
    crate::fsroot::without_birth_times(|| {
        let (why, _) = h.fails(
            "consent.bindKey",
            json!({"ref": "main:apps/w", "name": "summaries", "key": "work-key"}),
        );
        assert_eq!(why, "unsupported");
        h.ok(
            "consent.unbindKey",
            json!({"ref": "main:apps/w", "name": "summaries"}),
        );
    });
}

/// The core carries no request with a key: `arti_send` is the desktop
/// host's, which starts `artidir-keys send` once `guest.key` answers, and
/// `tool.call` answers it `unsupported` to a guest, the one that holds the
/// key among them, and to `mcp`, whatever its arguments; the shell and
/// the CLI run no tool at all.
#[test]
fn no_caller_sends_a_request_with_a_key_through_the_core() {
    let h = Harness::with(|s| asks_for_a_key(s, "apps/w"));
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    bind(&h, "main:apps/w");
    let (guest, _) = open_guest(&h, "main:apps/w");
    assert!(key_for(&h, &guest).is_ok());
    let request = json!({"app": "main:apps/w", "key": "summaries", "method": "POST", "path": "/v1/summaries", "body": "{}"});
    let mut folder_form = request.clone();
    folder_form["folder"] = json!("labs");
    for who in [guest, mcp(&h, &["main:apps/w"])] {
        for arguments in [&request, &folder_form, &json!({})] {
            let (why, _) = tool(&h, &who, "arti_send", arguments.clone()).unwrap_err();
            assert_eq!(why, "unsupported", "{who:?} {arguments}");
        }
    }
    for who in [Principal::shell(), Principal::cli()] {
        let (why, _) = tool(&h, &who, "arti_send", request.clone()).unwrap_err();
        assert_eq!(why, "forbidden", "{who:?} runs no tool at all");
    }
}

/// An app whose entry a link takes out of its folder is written under
/// another folder's grants: a key is refused it as a list is, `forbidden`
/// with `detail: "link"` and the entry's Ref.
#[test]
fn an_entry_a_link_takes_out_of_the_app_is_given_no_key() {
    let h = Harness::with(|s| {
        asks_for_a_key(s, "apps/w");
        s.file("root/pages/w.html", "<p>elsewhere</p>");
    });
    std::fs::remove_file(h.s.path.join("root/apps/w/app.html")).unwrap();
    h.s.symlink("root/apps/w/app.html", "../../pages/w.html");
    let inspected = h.ok("artifact.inspect", json!({"ref": "main:apps/w"}));
    assert_eq!(inspected["contract"]["keys"][0]["refused"], "link");
    let (why, data) = h.fails(
        "consent.bindKey",
        json!({"ref": "main:apps/w", "name": "summaries", "key": "work-key"}),
    );
    assert_eq!(
        (why.as_str(), &data["detail"], &data["ref"]),
        ("forbidden", &json!("link"), &json!("main:apps/w/app.html"))
    );
    assert!(
        !h.s.text("state/consents.json")
            .unwrap_or_default()
            .contains("work-key")
    );
}
