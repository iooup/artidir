//! `access.get`/`set`, `state.get`/`set`, and `prefs.get`/`set`.

use super::*;
use crate::limits::as_usize;

#[test]
fn agent_access_changes_only_with_the_revision_read() {
    let h = Harness::new();
    let got = h.ok("access.get", json!({}));
    assert_eq!(got["access"], json!({"version": 1}), "nothing by default");
    assert!(got.get("revision").is_none());
    let access = json!({"version": 1, "readAll": false, "apps": [{"ref": "main:apps/tasks", "visible": true}]});
    let set = h.ok(
        "access.set",
        json!({"access": access, "baseRevision": null}),
    );
    let revision = set["revision"].clone();
    assert_eq!(h.ok("access.get", json!({}))["access"], access);
    let (why, _) = h.fails(
        "access.set",
        json!({"access": {"version": 1}, "baseRevision": null}),
    );
    assert_eq!(why, "conflict", "it exists now");
    let stale = revision_of("something else");
    let (why, data) = h.fails(
        "access.set",
        json!({"access": {"version": 1}, "baseRevision": stale}),
    );
    assert_eq!(
        (why.as_str(), &data["current"]["revision"]),
        ("conflict", &revision)
    );
    h.ok(
        "access.set",
        json!({"access": {"version": 1, "createApps": true}, "baseRevision": revision}),
    );
    h.s.file("state/agents.json", "{ oops");
    let broken = h.ok("access.get", json!({}));
    assert_eq!(
        broken["access"],
        json!({"version": 1}),
        "unreadable settings grant nothing"
    );
    h.ok(
        "access.set",
        json!({"access": {"version": 1}, "baseRevision": broken["revision"]}),
    );
    let (why, _) = h
        .as_(&Principal::mcp("c"), "access.get", json!({}))
        .unwrap_err();
    assert_eq!(why, "forbidden", "the shell's alone");
}

/// A named set's name is one an agent can be started as: it names that
/// agent's records in machine state (`spec/mcp.md` §2).
#[test]
fn a_named_set_takes_only_a_name_an_agent_can_be_started_as() {
    let h = Harness::new();
    for bad in [
        "",
        "Scout",
        "-scout",
        "../x",
        "a/b",
        "scout.json",
        &"a".repeat(65),
    ] {
        let (why, data) = h.fails(
            "access.set",
            json!({"access": {"version": 1, "named": {bad: {}}}, "baseRevision": null}),
        );
        assert_eq!(why, "invalid_params", "{bad:?}");
        assert_eq!(
            data["pointer"],
            format!(
                "/access/named/{}",
                bad.replace('~', "~0").replace('/', "~1")
            ),
            "{bad:?}"
        );
    }
    assert!(
        h.s.text("state/agents.json").is_none(),
        "nothing was written"
    );
    let named = json!({"version": 1, "named": {
        "scout": {"readAll": true, "apps": [{"ref": "main:apps/tasks", "visible": true, "edit": "propose", "code": true}]},
        "night-report-2": {},
    }});
    h.ok("access.set", json!({"access": named, "baseRevision": null}));
    assert_eq!(h.ok("access.get", json!({}))["access"], named);
    let (why, _) = h.fails(
        "access.set",
        json!({"access": {"version": 1, "apps": [{"ref": "main:apps/tasks", "edit": "propose"}]},
            "baseRevision": null}),
    );
    assert_eq!(why, "invalid_params", "the shared set never proposes");
}

/// When the user last saw each app (decision 36): a Ref and an RFC 3339
/// time each, at most `SeenMax`; what is not a Ref or a time is refused on
/// writing and left out on reading.
#[test]
fn the_shell_keeps_when_each_app_was_seen() {
    let h = Harness::new();
    let seen = json!([
        {"ref": "main:apps/tasks", "at": "2026-11-04T10:00:00.250Z"},
        {"ref": "main:apps/notes", "at": "2026-11-03T09:00:00+07:00"},
    ]);
    let set = h.ok(
        "state.set",
        json!({"state": {"version": 1, "seen": seen}, "baseRevision": null}),
    );
    assert_eq!(h.ok("state.get", json!({}))["state"]["seen"], seen);
    let (why, _) = h.fails(
        "state.set",
        json!({"state": {"version": 1, "seen": [{"ref": "main:../up", "at": "2026-11-04T10:00:00Z"}]}, "baseRevision": set["revision"]}),
    );
    assert_eq!(why, "invalid_ref");
    for bad in ["yesterday", "2026-11-04", "2026-11-04T10:00:00"] {
        let (why, data) = h.fails(
            "state.set",
            json!({"state": {"version": 1, "seen": [{"ref": "main:apps/tasks", "at": bad}]}, "baseRevision": set["revision"]}),
        );
        assert_eq!(
            (why.as_str(), data["pointer"].as_str()),
            ("invalid_params", Some("/state/seen/0/at")),
            "{bad}"
        );
    }
    let many: Vec<Value> = (0..=SEEN_MAX)
        .map(|i| json!({"ref": format!("main:apps/a{i}"), "at": "2026-11-04T10:00:00Z"}))
        .collect();
    let (why, data) = h.fails(
        "state.set",
        json!({"state": {"version": 1, "seen": many}, "baseRevision": set["revision"]}),
    );
    assert_eq!(
        (why.as_str(), data["cap"].as_str()),
        ("too_large", Some("SeenMax"))
    );
    h.s.file(
        "state/state.json",
        r#"{ "version": 1, "seen": [{ "ref": "main:apps/a", "at": "2026-11-04T10:00:00Z" }, { "ref": "x", "at": "2026-11-04T10:00:00Z" }, { "ref": "main:apps/b", "at": "now" }] }"#,
    );
    assert_eq!(
        h.ok("state.get", json!({}))["state"]["seen"],
        json!([{"ref": "main:apps/a", "at": "2026-11-04T10:00:00Z"}]),
        "what is not a Ref and a time is left out"
    );
}

/// The rail as the user arranged it (`spec/api.md` §3): each entry an
/// app or a named group of apps, each app placed once, each group named
/// once, within `LayoutAppsMax`, `LayoutGroupsMax`, and
/// `GroupNameMaxBytes`; what breaks that is refused on writing and left
/// out on reading.
#[test]
fn the_shell_keeps_the_rails_layout() {
    let h = Harness::new();
    let layout = json!([
        {"ref": "main:apps/a"},
        {"group": "Trading", "apps": ["main:apps/b", "main:apps/c"]},
        {"group": "دفاتر", "apps": ["gone:apps/far"]},
        {"ref": "main:apps/d"},
    ]);
    let set = h.ok(
        "state.set",
        json!({"state": {"version": 1, "layout": layout}, "baseRevision": null}),
    );
    assert_eq!(
        h.ok("state.get", json!({}))["state"]["layout"],
        layout,
        "an app in an unavailable source keeps its place"
    );
    let base = &set["revision"];
    let refused = |layout: Value| {
        h.fails(
            "state.set",
            json!({"state": {"version": 1, "layout": layout}, "baseRevision": base}),
        )
    };
    for (bad, pointer) in [
        (json!([{}]), "/state/layout/0"),
        (
            json!([{"ref": "main:apps/a", "group": "X", "apps": ["main:apps/b"]}]),
            "/state/layout/0",
        ),
        (
            json!([{"ref": "main:apps/a", "apps": ["main:apps/b"]}]),
            "/state/layout/0",
        ),
        (json!([{"group": "X"}]), "/state/layout/0"),
        (json!([{"apps": ["main:apps/a"]}]), "/state/layout/0"),
        (json!([{"group": "X", "apps": []}]), "/state/layout/0/apps"),
        (
            json!([{"group": "", "apps": ["main:apps/a"]}]),
            "/state/layout/0/group",
        ),
        (
            json!([{"group": "  ", "apps": ["main:apps/a"]}]),
            "/state/layout/0/group",
        ),
        (
            json!([{"ref": "main:apps/a"}, {"group": "X", "apps": ["main:apps/b", "main:apps/a"]}]),
            "/state/layout/1/apps/1",
        ),
        (
            json!([{"ref": "main:apps/a"}, {"ref": "main:apps/a"}]),
            "/state/layout/1/ref",
        ),
        (
            json!([{"group": "X", "apps": ["main:apps/a"]}, {"group": "X", "apps": ["main:apps/b"]}]),
            "/state/layout/1/group",
        ),
    ] {
        let (why, data) = refused(bad.clone());
        assert_eq!(
            (why.as_str(), data["pointer"].as_str()),
            ("invalid_params", Some(pointer)),
            "{bad}"
        );
    }
    for bad in [
        json!([{"ref": "main:../up"}]),
        json!([{"group": "X", "apps": ["nowhere"]}]),
    ] {
        assert_eq!(refused(bad.clone()).0, "invalid_ref", "{bad}");
    }
    let long = "ب".repeat(as_usize::GROUP_NAME_MAX_BYTES / 2);
    h.ok(
        "state.set",
        json!({"state": {"version": 1, "layout": [{"group": long, "apps": ["main:apps/a"]}]}, "baseRevision": base}),
    );
    let base = &h.ok("state.get", json!({}))["revision"];
    let refused = |layout: Value| {
        h.fails(
            "state.set",
            json!({"state": {"version": 1, "layout": layout}, "baseRevision": base}),
        )
    };
    let groups: Vec<Value> = (0..=LAYOUT_GROUPS_MAX)
        .map(|i| json!({"group": format!("g{i}"), "apps": [format!("main:apps/a{i}")]}))
        .collect();
    let apps: Vec<Value> = (0..=LAYOUT_APPS_MAX)
        .map(|i| json!({"ref": format!("main:apps/a{i}")}))
        .collect();
    for (bad, cap, limit) in [
        (
            json!([{"group": format!("{long}x"), "apps": ["main:apps/a"]}]),
            "GroupNameMaxBytes",
            GROUP_NAME_MAX_BYTES,
        ),
        (Value::Array(groups), "LayoutGroupsMax", LAYOUT_GROUPS_MAX),
        (Value::Array(apps), "LayoutAppsMax", LAYOUT_APPS_MAX),
    ] {
        let (why, data) = refused(bad);
        assert_eq!(
            (why.as_str(), data["cap"].as_str(), data["limit"].as_u64()),
            ("too_large", Some(cap), Some(limit))
        );
    }
    h.s.file(
        "state/state.json",
        r#"{ "version": 1, "layout": [
            { "ref": "main:apps/a" }, {}, { "ref": "x" }, { "ref": "main:apps/a" },
            { "group": "One", "apps": ["main:apps/a", "main:apps/b", "y"] },
            { "group": "One", "apps": ["main:apps/c"] }, { "group": "", "apps": ["main:apps/d"] },
            { "group": "Gone", "apps": ["z"] }, { "group": "Both", "ref": "main:apps/e", "apps": ["main:apps/f"] }
        ] }"#,
    );
    assert_eq!(
        h.ok("state.get", json!({}))["state"]["layout"],
        json!([{"ref": "main:apps/a"}, {"group": "One", "apps": ["main:apps/b"]}]),
        "what does not place an app once, by a Ref, in a group named once, is left out"
    );
}

#[test]
fn shell_state_changes_only_with_the_revision_read() {
    let h = Harness::new();
    let got = h.ok("state.get", json!({}));
    assert_eq!(
        got["state"],
        json!({"version": 1}),
        "nothing pinned or recent"
    );
    assert!(got.get("revision").is_none());
    let state = json!({"version": 1, "pins": ["gone:apps/far"], "recents": ["main:apps/tasks", "main:notes/a.md"]});
    let set = h.ok("state.set", json!({"state": state, "baseRevision": null}));
    assert_eq!(
        h.ok("state.get", json!({}))["state"],
        state,
        "a pin in an unavailable source stays"
    );
    let (why, _) = h.fails(
        "state.set",
        json!({"state": {"version": 1}, "baseRevision": null}),
    );
    assert_eq!(why, "conflict", "it exists now");
    for bad in ["/etc/passwd", "main:../up", "nowhere"] {
        let (why, _) = h.fails(
            "state.set",
            json!({"state": {"version": 1, "pins": [bad]}, "baseRevision": set["revision"]}),
        );
        assert_eq!(why, "invalid_ref", "{bad}");
    }
    let many = |n: u64| -> Vec<String> { (0..n).map(|i| format!("main:{i}.md")).collect() };
    for (field, name, cap) in [
        ("recents", "RecentsMax", RECENTS_MAX),
        ("pins", "PinsMax", PINS_MAX),
    ] {
        let (why, data) = h.fails(
            "state.set",
            json!({"state": {"version": 1, field: many(cap + 1)}, "baseRevision": set["revision"]}),
        );
        assert_eq!(
            (why.as_str(), data["cap"].as_str(), data["limit"].as_u64()),
            ("too_large", Some(name), Some(cap)),
            "{field}"
        );
    }
    let full = h.ok(
        "state.set",
        json!({"state": {"version": 1, "pins": many(PINS_MAX), "recents": many(RECENTS_MAX)}, "baseRevision": set["revision"]}),
    );
    h.s.file("state/state.json", "{ oops");
    let broken = h.ok("state.get", json!({}));
    assert_eq!(broken["state"], json!({"version": 1}), "unreadable: empty");
    assert_ne!(broken["revision"], full["revision"]);
    let (why, _) = h.fails(
        "state.set",
        json!({"state": {"version": 1}, "baseRevision": null}),
    );
    assert_eq!(why, "conflict", "never overwritten without its revision");
    assert_eq!(h.s.text("state/state.json").unwrap(), "{ oops");
    h.ok(
        "state.set",
        json!({"state": {"version": 1}, "baseRevision": broken["revision"]}),
    );
    h.s.file(
        "state/state.json",
        r#"{ "version": 1, "pins": ["main:apps/a", "main:../up"], "recents": ["x"] }"#,
    );
    let read = h.ok("state.get", json!({}));
    assert_eq!(
        read["state"],
        json!({"version": 1, "pins": ["main:apps/a"], "recents": []}),
        "what is not a Ref is left out"
    );
    let (why, _) = h
        .as_(&Principal::mcp("c"), "state.get", json!({}))
        .unwrap_err();
    assert_eq!(why, "forbidden", "the shell's alone");
}

#[test]
fn preferences_merge_a_patch_and_an_ignored_file_needs_an_explicit_reset() {
    let h = Harness::new();
    let got = h.ok("prefs.get", json!({}));
    assert_eq!(got["preferences"], json!({"version": 1}));
    let set = h.ok(
        "prefs.set",
        json!({"patch": {"theme": "dark", "keybindings": {"save": "cmd+s"}}}),
    );
    assert_eq!(set["preferences"]["theme"], "dark");
    assert!(
        h.s.text("root/.artidir/preferences.json")
            .unwrap()
            .contains("\"theme\": \"dark\"")
    );
    let merged = h.ok(
        "prefs.set",
        json!({"patch": {"theme": null, "keybindings": {"find": "cmd+f"}}, "baseRevision": set["revision"]}),
    );
    assert_eq!(
        merged["preferences"],
        json!({"version": 1, "keybindings": {"save": "cmd+s", "find": "cmd+f"}})
    );
    let (why, _) = h.fails(
        "prefs.set",
        json!({"patch": {}, "baseRevision": set["revision"]}),
    );
    assert_eq!(why, "conflict");
    h.s.file("root/.artidir/preferences.json", "[ not an object ]");
    let ignored = h.ok("prefs.get", json!({}));
    assert_eq!(ignored["advisory"], "preferences_invalid");
    assert_eq!(ignored["preferences"], json!({"version": 1}));
    let (why, _) = h.fails("prefs.set", json!({"patch": {"theme": "light"}}));
    assert_eq!(why, "conflict", "never overwritten without its revision");
    assert_eq!(
        h.s.text("root/.artidir/preferences.json").unwrap(),
        "[ not an object ]"
    );
    let reset = h.ok(
        "prefs.set",
        json!({"patch": {"theme": "light"}, "baseRevision": ignored["revision"]}),
    );
    assert_eq!(
        reset["preferences"],
        json!({"version": 1, "theme": "light"})
    );
    let big = "x".repeat(as_usize::PREFERENCES_MAX_BYTES);
    let (why, data) = h.fails(
        "prefs.set",
        json!({"patch": {"big": big}, "baseRevision": reset["revision"]}),
    );
    assert_eq!(
        (why.as_str(), &data["cap"]),
        ("too_large", &json!("PreferencesMaxBytes"))
    );
    let (why, _) = h.fails(
        "file.read",
        json!({"ref": "main:.artidir/preferences.json"}),
    );
    assert_eq!(why, "invalid_ref", "hidden: reached through prefs.* only");
}

/// A settings file the system refuses to write is `unavailable` with
/// `denied`, as a file is, not a bug's `internal`.
#[test]
fn a_settings_file_the_system_refuses_is_unavailable() {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::new();
    let state = h.s.path.join("state");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o555)).unwrap();
    let refused = h.fails(
        "state.set",
        json!({"state": {"version": 1}, "baseRevision": null}),
    );
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        (refused.0.as_str(), &refused.1["detail"]),
        ("unavailable", &json!("denied"))
    );
    assert!(refused.1.get("ref").is_none(), "machine state has no Ref");
}

/// A settings file above `SettingsMaxBytes` is read as not valid
/// everywhere: Settings shows the grants an agent's server would have —
/// none — and its revision lets the shell replace it.
#[test]
fn a_settings_file_above_its_cap_grants_nothing_and_can_be_replaced() {
    let h = Harness::new();
    let pad = "x".repeat(as_usize::SETTINGS_MAX_BYTES);
    let large = format!(r#"{{ "version": 1, "readAll": true, "pad": "{pad}" }}"#);
    h.s.file("state/agents.json", &large);
    let got = h.ok("access.get", json!({}));
    assert_eq!(got["access"], json!({"version": 1}), "nothing is granted");
    assert_eq!(got["revision"], json!(revision_of(&large)));
    h.ok(
        "access.set",
        json!({"access": {"version": 1}, "baseRevision": got["revision"]}),
    );
    assert_eq!(
        h.ok("access.get", json!({}))["access"],
        json!({"version": 1})
    );
    let state = format!(r#"{{ "version": 1, "pins": ["main:apps/a"], "pad": "{pad}" }}"#);
    h.s.file("state/state.json", &state);
    let got = h.ok("state.get", json!({}));
    assert_eq!(got["state"]["pins"], Value::Null, "nothing is kept");
    assert_eq!(got["revision"], json!(revision_of(&state)));
}

/// A core over `sources`, each an id and a folder under the scratch,
/// made with a note in it unless it is `missing`, with machine state in
/// `state/`.
fn over(sources: &[(&str, &str)]) -> Harness {
    let s = Scratch::new();
    for (_, folder) in sources.iter().filter(|(_, f)| *f != "missing") {
        s.file(&format!("{folder}/note.md"), "note\n");
    }
    let d = on_fake_clock(Config {
        sources: sources
            .iter()
            .map(|(id, folder)| SourceConfig {
                id: (*id).into(),
                root: s.path.join(folder),
            })
            .collect(),
        state: Some(s.path.join("state")),
        workspace: None,
    });
    Harness { s, d }
}

/// A core with machine state and no source, as a phone's beside a Mac
/// (`spec/refs-and-storage.md` §6): the shell keeps its state, and its
/// look in machine state; nothing else comes with no source.
#[test]
fn a_core_with_no_source_keeps_the_shell_s_state_and_its_look() {
    let h = over(&[]);
    let empty = h.ok("state.get", json!({}));
    assert!(empty.get("revision").is_none(), "{empty}");
    let pins = json!(["main:apps/board"]);
    h.ok(
        "state.set",
        json!({"state": {"pins": pins}, "baseRevision": null}),
    );
    assert_eq!(h.ok("state.get", json!({}))["state"]["pins"], pins);
    let look = h.ok("prefs.get", json!({}));
    assert_eq!(look["preferences"], json!({"version": 1}));
    assert!(look.get("revision").is_none(), "{look}");
    let set = h.ok("prefs.set", json!({"patch": {"theme": "dark"}}));
    assert_eq!(h.ok("prefs.get", json!({}))["preferences"]["theme"], "dark");
    assert_eq!(
        h.ok("prefs.get", json!({}))["revision"],
        set["revision"],
        "one file"
    );
    assert!(
        h.s.text("state/preferences.json")
            .unwrap()
            .contains("\"theme\": \"dark\""),
        "in machine state"
    );
    h.ok("access.get", json!({}));
    h.ok("devices.get", json!({}));
    for method in ["history.list", "source.list"] {
        let (why, data) = h.fails(method, json!({}));
        assert_eq!(
            (why.as_str(), &data["detail"]),
            ("forbidden", &json!("not_granted")),
            "{method}: as before, nothing on no source"
        );
    }
}

/// Without a workspace folder, the look is kept in machine state, and no
/// other source's folder holds it.
#[test]
fn without_a_workspace_folder_the_look_is_kept_in_machine_state() {
    let h = over(&[("other", "other")]);
    h.ok("prefs.set", json!({"patch": {"density": "compact"}}));
    assert_eq!(
        h.ok("prefs.get", json!({}))["preferences"]["density"],
        "compact"
    );
    assert!(h.s.exists("state/preferences.json"));
    assert!(!h.s.exists("other/.artidir"), "never another source's");
}

/// A workspace folder that is configured but unavailable keeps its look:
/// a change is refused, and machine state neither takes it nor stands in.
#[test]
fn a_workspace_folder_that_is_unavailable_keeps_the_look() {
    let h = over(&[("main", "missing")]);
    let refused = h.fails("prefs.set", json!({"patch": {"theme": "dark"}}));
    assert_eq!(refused.0, "unavailable", "{refused:?}");
    assert!(!h.s.exists("state/preferences.json"));
    h.s.file(
        "state/preferences.json",
        "{\"version\": 1, \"theme\": \"light\"}",
    );
    if let Ok(read) = h.as_(&Principal::shell(), "prefs.get", json!({})) {
        assert!(read["preferences"].get("theme").is_none(), "{read}");
    }
}

/// With a workspace folder, the look is the workspace's: a look left in
/// machine state is not read.
#[test]
fn with_a_workspace_folder_a_look_left_in_machine_state_is_not_read() {
    let h = Harness::new();
    h.s.file(
        "state/preferences.json",
        "{\"version\": 1, \"theme\": \"dark\"}",
    );
    assert_eq!(
        h.ok("prefs.get", json!({}))["preferences"],
        json!({"version": 1})
    );
}
