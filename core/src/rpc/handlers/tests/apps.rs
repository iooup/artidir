//! `app.create`: a new app, named, staged whole, and from a template.

use super::*;

#[test]
fn app_create_names_publishes_whole_and_reports_its_issues() {
    let h = Harness::new();
    let created = h.ok(
        "app.create",
        json!({"name": "  Café & Tasks!! ", "files": [
            {"file": "app.html", "text": "<script>alert(1)</script>"},
            {"file": "data/a.json", "text": "[1]"},
            {"file": "assets/logo.png", "base64": "iVBORw=="}
        ]}),
    );
    assert_eq!(created["ref"], "main:apps/caf-tasks");
    assert!(
        created["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["code"] == "uses_modal_dialog")
    );
    assert_eq!(
        h.s.text("root/apps/caf-tasks/arti.json").unwrap(),
        "{\n  \"arti\": 2,\n  \"name\": \"  Café & Tasks!! \"\n}\n"
    );
    assert!(h.s.exists("root/apps/caf-tasks/assets/logo.png"));
    let arabic = h.ok(
        "app.create",
        json!({"name": "مهام", "files": [{"file": "app.html", "text": "x"}]}),
    );
    assert_eq!(
        arabic["ref"], "main:apps/app",
        "a name with no ASCII letters"
    );
    let (why, _) = h.fails(
        "app.create",
        json!({"name": "Bad", "files": [{"file": "data/x.json", "text": "{oops"}]}),
    );
    assert_eq!(why, "invalid_json");
    let (why, _) = h.fails(
        "app.create",
        json!({"name": "Deep", "files": [{"file": "sub/Arti.JSON", "text": "{}"}]}),
    );
    assert_eq!(why, "forbidden", "no manifest in any spelling or folder");
    assert_eq!(
        h.s.names("root/apps"),
        ["app", "caf-tasks"],
        "nothing staged is left"
    );
    let history = h.ok("history.list", json!({"ref": "main:apps/app/app.html"}));
    assert_eq!(history["entries"][0]["op"], "create");
}

#[test]
fn app_create_from_a_page_takes_its_bytes_as_the_entry_and_leaves_the_page_as_it_was() {
    let page = "<!doctype html><title>Daily</title><script>localStorage.n = 1</script>\n";
    let h = Harness::with(|s| {
        s.file("root/pages/daily.html", page);
        s.file("root/pages/notes.md", "# notes");
        s.file("root/private/secret.html", "secret");
        s.symlink("root/pages/link.html", "../private/secret.html");
        s.symlink("root/pages/notes.html", "notes.md");
    });
    let made = h.ok(
        "app.create",
        json!({"name": "Daily", "from": "main:pages/daily.html"}),
    );
    assert_eq!(made["ref"], "main:apps/daily");
    assert_eq!(h.s.text("root/apps/daily/app.html").unwrap(), page);
    assert_eq!(
        h.s.text("root/apps/daily/arti.json").unwrap(),
        "{\n  \"arti\": 2,\n  \"name\": \"Daily\"\n}\n"
    );
    assert_eq!(h.s.text("root/pages/daily.html").unwrap(), page, "it stays");
    let again = h.ok(
        "app.create",
        json!({"name": "Daily", "from": "main:pages/daily.html",
               "files": [{"file": "data/storage/n.json", "text": "1"}]}),
    );
    assert_eq!(again["ref"], "main:apps/daily-2", "never over another");
    assert_eq!(
        h.s.text("root/apps/daily-2/data/storage/n.json").unwrap(),
        "1"
    );
    // Refused before anything is made.
    let refused = |params: Value| h.fails("app.create", params);
    let (why, data) =
        refused(json!({"name": "T", "from": "main:pages/daily.html", "template": "list"}));
    assert_eq!(
        (why.as_str(), &data["pointer"]),
        ("invalid_params", &json!("/from"))
    );
    for page in ["main:pages/notes.md", "main:pages/notes.html"] {
        let (why, data) = refused(json!({"name": "M", "from": page}));
        assert_eq!(
            (why.as_str(), &data["pointer"]),
            ("invalid_params", &json!("/from")),
            "{page}: no page, by its name or by what it links to"
        );
    }
    let (why, data) = refused(json!({"name": "F", "from": "main:pages/daily.html",
        "files": [{"file": "App.html", "text": "x"}]}));
    assert_eq!(
        (why.as_str(), &data["pointer"]),
        ("invalid_params", &json!("/from"))
    );
    assert_eq!(
        refused(json!({"name": "G", "from": "main:pages/gone.html"})).0,
        "not_found"
    );
    assert_eq!(
        refused(json!({"name": "R", "from": "nowhere:x.html"})).0,
        "invalid_ref"
    );
    assert_eq!(h.s.names("root/apps"), ["daily", "daily-2"]);
    // An agent takes a page only where it reads, and the file it resolves
    // to, too.
    let agent = |read: &[&str]| {
        h.d.mint_mcp(
            &Ctx::background(),
            "c",
            &crate::rpc::McpGrants {
                read: read.iter().map(|r| (*r).to_owned()).collect(),
                create_apps: true,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let reads_pages = agent(&["main:pages"]);
    let made = h
        .as_(
            &reads_pages,
            "app.create",
            json!({"name": "Mine", "from": "main:pages/daily.html"}),
        )
        .unwrap();
    assert_eq!(made["ref"], "main:apps/mine");
    let (why, _) = h
        .as_(
            &reads_pages,
            "app.create",
            json!({"name": "L", "from": "main:pages/link.html"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "a link out of what it reads");
    let (why, _) = h
        .as_(
            &agent(&[]),
            "app.create",
            json!({"name": "N", "from": "main:pages/daily.html"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden");
    let (why, _) = h
        .as_(
            &agent(&[]),
            "app.create",
            json!({"name": "N", "from": "main:pages/none.html"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "nothing said of what it may not read");
    assert_eq!(h.s.names("root/apps"), ["daily", "daily-2", "mine"]);
}

#[test]
fn app_create_from_a_template_names_its_manifest_and_takes_the_caller_s_files_over_it() {
    let h = Harness::new();
    let contract = h.ok("core.contract", json!({}));
    assert_eq!(
        contract["templates"],
        json!([
            "blank",
            "list",
            "board",
            "journal",
            "tracker",
            "dashboard",
            "notebook",
            "room"
        ])
    );
    let created = h.ok(
        "app.create",
        json!({"name": "Groceries", "template": "list",
               "files": [{"file": "data/items.json", "text": "{ \"version\": 1, \"values\": [null], \"items\": [{ \"id\": \"a\", \"text\": \"Milk\", \"done\": false }] }"}]}),
    );
    assert_eq!(created["ref"], "main:apps/groceries");
    assert_eq!(created["issues"], json!([]), "a template checks clean");
    let manifest = h.s.text("root/apps/groceries/arti.json").unwrap();
    assert_eq!(
        manifest,
        "{\n  \"arti\": 2,\n  \"name\": \"Groceries\",\n  \"icon\": \"check\",\n  \"accent\": \"#2f6f5e\",\n  \"inbox\": {\n    \"folder\": \"inbox\",\n    \"ext\": \"txt\",\n    \"desc\": \"Items, one a line\"\n  },\n  \"tile\": {\n    \"file\": \"items.json\",\n    \"shape\": \"grid\"\n  },\n  \"schemas\": {\n    \"items.json\": \"schemas/items.v1.json\"\n  }\n}\n",
        "the template's manifest, renamed, its members in their order"
    );
    assert!(
        h.s.text("root/apps/groceries/data/items.json")
            .unwrap()
            .contains("Milk"),
        "the caller's file wins"
    );
    for rel in ["app.html", "README.md", "schemas/items.v1.json"] {
        assert!(h.s.exists(&format!("root/apps/groceries/{rel}")), "{rel}");
    }
    let readme = h.s.text("root/apps/groceries/README.md").unwrap();
    assert_eq!(
        readme.lines().next(),
        Some("# Groceries"),
        "named as the manifest is"
    );
    let page = h.s.text("root/apps/groceries/app.html").unwrap();
    assert!(
        page.contains("<title>Groceries</title>"),
        "the page's title too"
    );
    let journal = h.ok("app.create", json!({"name": "Days", "template": "journal"}));
    assert_eq!(journal["ref"], "main:apps/days");
    assert!(
        !h.s.exists("root/apps/days/data"),
        "a template with no data files makes no data/"
    );
    let (why, _) = h.fails(
        "app.create",
        json!({"name": "T", "template": "spreadsheet"}),
    );
    assert_eq!(why, "invalid_params");
}

#[test]
fn app_create_refuses_past_its_caps_before_anything_is_made() {
    use crate::limits::{CREATE_APP_MAX_BYTES, CREATE_APP_MAX_FILES};
    let h = Harness::new();
    let files = |n: u64| -> Vec<Value> {
        (0..n)
            .map(|i| json!({"file": format!("f{i}.txt"), "text": "x"}))
            .collect()
    };
    let (why, _) = h.fails(
        "app.create",
        json!({"name": "Many", "files": files(CREATE_APP_MAX_FILES + 1)}),
    );
    assert_eq!(why, "invalid_params", "the params' own schema caps `files`");
    // The template's files count too; its manifest, which the core writes,
    // does not.
    let blank = crate::templates::named("blank").unwrap().files;
    let theirs = u64::try_from(blank.len()).unwrap() - 1;
    let refused = |data: &Value| {
        (
            data["cap"].as_str().map(str::to_owned),
            data["limit"].as_u64(),
            data["actual"].as_u64(),
        )
    };
    let (why, data) = h.fails(
        "app.create",
        json!({"name": "Many", "template": "blank",
               "files": files(CREATE_APP_MAX_FILES - theirs + 1)}),
    );
    assert_eq!(why, "too_large");
    assert_eq!(
        refused(&data),
        (
            Some("CreateAppMaxFiles".to_owned()),
            Some(CREATE_APP_MAX_FILES),
            Some(CREATE_APP_MAX_FILES + 1)
        )
    );
    let half = "x".repeat(usize::try_from(CREATE_APP_MAX_BYTES / 2 + 1).unwrap());
    let (why, data) = h.fails(
        "app.create",
        json!({"name": "Big", "files": [
            {"file": "a.txt", "text": half},
            {"file": "b.txt", "text": half}
        ]}),
    );
    assert_eq!(why, "too_large");
    assert_eq!(
        refused(&data),
        (
            Some("CreateAppMaxBytes".to_owned()),
            Some(CREATE_APP_MAX_BYTES),
            Some(CREATE_APP_MAX_BYTES + 2)
        )
    );
    assert!(!h.s.exists("root/apps/many") && !h.s.exists("root/apps/big"));
    let full = h.ok(
        "app.create",
        json!({"name": "Full", "template": "blank",
               "files": files(CREATE_APP_MAX_FILES - theirs)}),
    );
    assert_eq!(full["ref"], "main:apps/full");
    assert_eq!(h.s.names("root/apps"), ["full"], "nothing staged is left");
}

/// A new app stopped at any of its steps says that it stopped
/// (`spec/limits.md`, `GuestRequestMaxSecs`) and has made nothing, so its
/// caller, asking again, gets the name it asked for; or it is answered
/// whole: the app is there, its files are in history once, and an agent
/// that made it writes its data at once (`spec/mcp.md` §2).
#[test]
fn an_app_stopped_at_any_step_is_not_made_or_is_answered() {
    let h = Harness::with(apps);
    let params = json!({"name": "fresh", "files": [
        {"file": "app.html", "text": "x"},
        {"file": "data/a.json", "text": "[1]"}
    ]});
    let grants = crate::rpc::McpGrants {
        create_apps: true,
        ..Default::default()
    };
    let made = || -> Vec<String> {
        let mut names = h.s.names("root/apps");
        names.retain(|name| name.starts_with("fresh"));
        names
    };
    let recorded = || {
        let listed = h.ok(
            "history.list",
            json!({"ref": "main:apps/fresh/app.html", "limit": 1000}),
        );
        listed["entries"].as_array().unwrap().len()
    };
    for agent in [false, true] {
        let what = if agent {
            "an agent's app.create"
        } else {
            "the shell's app.create"
        };
        let whole = stopped_at_each_step(what, |ctx| {
            for name in made() {
                std::fs::remove_dir_all(h.s.path.join("root/apps").join(name)).unwrap();
            }
            // Minted again, an agent holds nothing of an app made before.
            let who = if agent {
                h.d.mint_mcp(&Ctx::background(), "a", &grants).unwrap()
            } else {
                Principal::shell()
            };
            let before = recorded();
            let answer = answered(&h, ctx, &who, "app.create", &params);
            if answer.get("error").is_some() {
                assert_eq!(
                    (made(), recorded()),
                    (Vec::new(), before),
                    "{what} answered {answer} and made something"
                );
                let again = answered(&h, &Ctx::background(), &who, "app.create", &params);
                assert_eq!(
                    again["result"]["ref"], "main:apps/fresh",
                    "{what}, asked again"
                );
            } else {
                assert_eq!(
                    (made(), recorded()),
                    (vec!["fresh".to_owned()], before + 1),
                    "{what} answered {answer}"
                );
                let wrote = answered(
                    &h,
                    &Ctx::background(),
                    &who,
                    "file.create",
                    &json!({"ref": "main:apps/fresh/data/b.json", "content": "[2]"}),
                );
                assert!(
                    wrote.get("result").is_some(),
                    "{what}: its maker writes its data: {wrote}"
                );
            }
            answer
        });
        assert_eq!(whole["result"]["ref"], "main:apps/fresh", "{what}: {whole}");
    }
}
