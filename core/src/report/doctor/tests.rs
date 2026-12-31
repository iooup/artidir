//! `artidir doctor` over real folders (`spec/cli.md` §2.1). Nothing here
//! depends on the order the system lists entries in.

use super::{doctor, watch_issues};
use crate::fsroot::watcher::SystemLimits;
use crate::fsroot::{Kind, Leftover};
use crate::limits::WATCH_MAX_PATHS;
use crate::policy::Principal;
use crate::refs::SourceId;
use crate::rpc::Ctx;
use crate::testing::{Scratch, ctx, departures, tree};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// 2026-01-02T03:04:05Z.
fn when() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_323_045)
}

/// Sets the modification time of the file or folder at `path`.
fn touch(path: &Path, time: SystemTime) {
    fs::File::open(path).unwrap().set_modified(time).unwrap();
}

fn leftover(folder: &str, name: &str, kind: Kind, bytes: u64) -> Leftover {
    Leftover {
        folder: folder.to_owned(),
        name: name.to_owned(),
        kind,
        bytes,
        modified: Some(when()),
    }
}

/// A workspace with what interrupted writes left: a temporary file in an
/// app's `data/`, a staged folder among the apps, one in `.artidir/`; and
/// what the search must pass over: one in `.git/`, and folders reached
/// only through symlinks.
fn workspace(s: &Scratch) {
    s.file("root/apps/w/app.html", "<p>w</p>");
    s.file(
        "root/apps/w/data/.artidir-tmp-00000000000000aa",
        "twelve bytes",
    );
    s.file(
        "root/apps/.artidir-tmp-00000000000000bb/app.html",
        "ten bytes!",
    );
    s.file(
        "root/apps/.artidir-tmp-00000000000000bb/data/x.json",
        "fourteen bytes",
    );
    s.file("root/.artidir/preferences.json", "{ \"version\": 1 }\n");
    s.file("root/.artidir/.artidir-tmp-00000000000000cc", "five!");
    s.file(
        "root/.git/.artidir-tmp-00000000000000dd",
        "not ours to report",
    );
    s.file("outside/.artidir-tmp-00000000000000ee", "outside the root");
    s.symlink("root/notes/out", "../../outside");
    s.symlink("root/notes/apps", "../apps");
    for rel in [
        "root/apps/w/data/.artidir-tmp-00000000000000aa",
        "root/apps/.artidir-tmp-00000000000000bb",
        "root/.artidir/.artidir-tmp-00000000000000cc",
    ] {
        touch(&s.path.join(rel), when());
    }
}

#[test]
fn the_search_finds_what_writes_left_and_nothing_through_a_link_or_another_hidden_folder() {
    let s = Scratch::new();
    workspace(&s);
    let found = s
        .root()
        .leftovers(
            &ctx(),
            &[".artidir"],
            &["APP.HTML", "arti.json"],
            32,
            50_000,
        )
        .unwrap();
    assert!(!found.truncated);
    assert_eq!(
        found.marked,
        ["apps/w"],
        "in any case; never in a staged folder or through a link"
    );
    assert_eq!(
        found.found,
        [
            leftover(".artidir", ".artidir-tmp-00000000000000cc", Kind::File, 5),
            leftover("apps", ".artidir-tmp-00000000000000bb", Kind::Folder, 24),
            leftover(
                "apps/w/data",
                ".artidir-tmp-00000000000000aa",
                Kind::File,
                12
            ),
        ]
    );
    let without = s.root().leftovers(&ctx(), &[], &[], 32, 50_000).unwrap();
    assert!(without.marked.is_empty(), "nothing marked unless asked");
    assert_eq!(without.found.len(), 2, "no hidden folder unless named");
}

#[test]
fn the_search_says_when_it_stopped_at_a_bound() {
    let s = Scratch::new();
    workspace(&s);
    let few = s
        .root()
        .leftovers(&ctx(), &[".artidir"], &[], 32, 3)
        .unwrap();
    assert!(few.truncated, "three entries do not reach them all");
    let shallow = s
        .root()
        .leftovers(&ctx(), &[".artidir"], &[], 2, 50_000)
        .unwrap();
    assert!(shallow.truncated, "apps/w/data is three levels down");
    assert_eq!(
        shallow
            .found
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        [
            ".artidir-tmp-00000000000000cc",
            ".artidir-tmp-00000000000000bb"
        ]
    );
}

/// Machine state naming the workspace and three mounted folders, one of
/// them missing and one inside another's, with a temporary file of its
/// own.
fn machine(s: &Scratch) {
    workspace(s);
    s.file("books/b.md", "b");
    s.dir("books/inner");
    let root = |rel: &str| s.path.join(rel).to_string_lossy().into_owned();
    s.file(
        "state/sources.json",
        &json!({
            "version": 1,
            "main": root("root"),
            "sources": [
                { "id": "books", "root": root("books") },
                { "id": "Not An Id", "root": root("books") },
                { "id": "main", "root": root("books") },
                { "id": "books", "root": root("gone") },
                { "id": "gone", "root": root("gone") },
                { "id": "inner", "root": root("books/inner") }
            ]
        })
        .to_string(),
    );
    s.file("state/.artidir-tmp-0000000000000011", "abc");
    touch(&s.path.join("state/.artidir-tmp-0000000000000011"), when());
}

#[test]
fn the_report_names_places_by_ids_and_rels_and_writes_nothing() {
    let s = Scratch::new();
    machine(&s);
    let before = tree(&s.path);
    let report = doctor(&ctx(), &s.path.join("state"), &s.path.join("default"), None);
    assert_eq!(tree(&s.path), before, "read-only");
    let value = serde_json::to_value(&report).unwrap();
    assert!(
        !value.to_string().contains(s.path.to_str().unwrap()),
        "path-free"
    );
    assert_eq!(value["reportVersion"], 1);
    assert_eq!(value["workspaceChosen"], true);
    assert_eq!(
        value["state"],
        json!({ "present": true, "truncated": false, "temporary": [
            { "folder": ".", "name": ".artidir-tmp-0000000000000011", "kind": "file",
              "bytes": 3, "modified": "2026-01-02T03:04:05Z" }
        ]})
    );
    let sources = value["sources"].as_array().unwrap();
    let ids: Vec<(&str, &str, bool)> = sources
        .iter()
        .map(|s| {
            (
                s["id"].as_str().unwrap(),
                s["kind"].as_str().unwrap(),
                s["available"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        ids,
        [
            ("main", "main", true),
            ("books", "mounted", true),
            ("gone", "mounted", false),
            ("inner", "mounted", false)
        ]
    );
    assert_eq!(sources[3]["overlaps"], "books");
    let folders: Vec<&str> = sources[0]["temporary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["folder"].as_str().unwrap())
        .collect();
    assert_eq!(folders, [".artidir", "apps", "apps/w/data"]);
    assert_eq!(sources[1]["temporary"], json!([]));
    assert!(
        sources[2].get("temporary").is_none(),
        "unavailable: unknown"
    );
    let issues: Vec<(&str, &str, &str)> = value["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| !i["at"].as_str().unwrap().starts_with("/watch"))
        .map(|i| {
            (
                i["code"].as_str().unwrap(),
                i["severity"].as_str().unwrap(),
                i["at"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        issues,
        [
            ("temporary_left", "advisory", "/state/temporary"),
            ("temporary_left", "advisory", "/sources/0/temporary"),
            ("source_unavailable", "warning", "/sources/2"),
            ("source_overlaps", "warning", "/sources/3"),
        ]
    );
    assert_eq!(value["watch"]["maxPaths"], WATCH_MAX_PATHS);
}

#[test]
fn the_sources_are_those_the_dispatcher_lists() {
    // Both read `sources.json` with `SourcesFile::wanted`; this holds what
    // each makes of it together.
    let s = Scratch::new();
    machine(&s);
    let report = doctor(&ctx(), &s.path.join("state"), &s.path.join("default"), None);
    let d = s.machine(s.path.join("default"));
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "source.list", "params": {}});
    let listed: Value = serde_json::from_str(
        d.call(
            &Ctx::background(),
            &Principal::shell(),
            &request.to_string(),
        )
        .text()
        .unwrap(),
    )
    .unwrap();
    type Seen = (String, String, bool, Option<String>);
    let listed: Vec<Seen> = listed["result"]["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["id"].as_str().unwrap().to_owned(),
                s["kind"].as_str().unwrap().to_owned(),
                s["available"].as_bool().unwrap(),
                s["overlaps"].as_str().map(str::to_owned),
            )
        })
        .collect();
    let reported: Vec<Seen> = report
        .sources
        .iter()
        .map(|s| {
            (
                s.id.clone(),
                s.kind.clone(),
                s.available,
                s.overlaps.clone(),
            )
        })
        .collect();
    assert_eq!(reported, listed);
}

/// A source whose folder overlaps an earlier source's, or machine
/// state, is reported as every process's table lists it: not available,
/// with the source it overlaps, warned of, and not searched.
#[test]
fn a_source_that_overlaps_is_reported_as_the_table_lists_it() {
    let s = Scratch::new();
    workspace(&s);
    s.file("root/apps/w/data/.artidir-tmp-0000000000000012", "abc");
    s.dir("state/inner");
    let root = |rel: &str| s.path.join(rel).to_string_lossy().into_owned();
    s.file(
        "state/sources.json",
        &json!({
            "version": 1,
            "main": root("root"),
            "sources": [
                { "id": "apps", "root": root("root/apps") },
                { "id": "up", "root": root("") },
                { "id": "own", "root": root("state/inner") }
            ]
        })
        .to_string(),
    );
    let report = doctor(&ctx(), &s.path.join("state"), &s.path.join("default"), None);
    let value = serde_json::to_value(&report).unwrap();
    assert!(
        !value.to_string().contains(s.path.to_str().unwrap()),
        "path-free"
    );
    assert_eq!(
        value["sources"][1],
        json!({ "id": "apps", "kind": "mounted", "available": false, "overlaps": "main" })
    );
    for index in [2, 3] {
        assert_eq!(value["sources"][index]["available"], false, "{value}");
        assert!(value["sources"][index].get("overlaps").is_none(), "{value}");
        assert!(
            value["sources"][index].get("temporary").is_none(),
            "{value}"
        );
    }
    let issues: Vec<(&str, &str)> = report
        .issues
        .iter()
        .filter(|i| i.code.starts_with("source_"))
        .map(|i| (i.code.as_str(), i.at.as_deref().unwrap_or("")))
        .collect();
    assert_eq!(
        issues,
        [
            ("source_overlaps", "/sources/1"),
            ("source_machine_state", "/sources/2"),
            ("source_machine_state", "/sources/3"),
        ]
    );
}

#[test]
fn without_machine_state_it_says_so_and_makes_nothing() {
    let s = Scratch::new();
    let report = doctor(&ctx(), &s.path.join("state"), &s.path.join("default"), None);
    assert!(!s.exists("state") && !s.exists("default"), "nothing made");
    let value = serde_json::to_value(&report).unwrap();
    assert_eq!(value["state"], json!({ "present": false }));
    assert_eq!(value["workspaceChosen"], false);
    assert_eq!(
        value["sources"],
        json!([{ "id": "main", "kind": "main", "available": false }])
    );
    let codes: Vec<&str> = report
        .issues
        .iter()
        .filter(|i| !i.at.as_deref().unwrap_or("").starts_with("/watch"))
        .map(|i| i.code.as_str())
        .collect();
    assert_eq!(codes, ["state_absent", "source_unavailable"]);
}

#[test]
fn an_unreadable_sources_file_leaves_the_default_workspace_alone() {
    let s = Scratch::new();
    s.file("state/sources.json", "{ not json");
    s.dir("default");
    let report = doctor(&ctx(), &s.path.join("state"), &s.path.join("default"), None);
    assert_eq!(report.issues[0].code, "sources_invalid");
    assert_eq!(report.issues[0].at.as_deref(), Some("/state"));
    assert!(!report.workspace_chosen);
    let sources: Vec<(&str, bool)> = report
        .sources
        .iter()
        .map(|s| (s.id.as_str(), s.available))
        .collect();
    assert_eq!(sources, [("main", true)]);
}

#[test]
fn the_sources_file_keeps_the_first_of_each_valid_id() {
    let file: crate::rpc::SourcesFile = serde_json::from_value(json!({
        "version": 1,
        "sources": [
            { "id": "a", "root": "/a" },
            { "id": "main", "root": "/m" },
            { "id": "A", "root": "/b" },
            { "id": "a", "root": "/c" },
            { "id": "b", "root": "/d" }
        ]
    }))
    .unwrap();
    let sources: Vec<(String, String)> = file
        .wanted(Path::new("/w"))
        .into_iter()
        .map(|(id, path)| (id.to_string(), path.to_string_lossy().into_owned()))
        .collect();
    assert_eq!(
        sources,
        [
            ("main".to_owned(), "/w".to_owned()),
            ("a".to_owned(), "/a".to_owned()),
            ("b".to_owned(), "/d".to_owned())
        ]
    );
    assert_eq!(
        crate::rpc::SourcesFile::default().wanted(Path::new("/w")),
        [(SourceId::main(), Path::new("/w").to_path_buf())]
    );
}

/// The marker of the skill this artidir carries, and one of another.
const CURRENT: &str = include_str!("skill.json");
const OTHER: &str = "{ \"skill\": \"artidir\", \"digest\": \"sha256:0000\" }\n";

/// Homes whose places hold artidir's skill in each state: `one` a current
/// copy where agents read skills and a link to a current app's skill where
/// Claude Code does, `two` a stale copy and a folder artidir did not mark,
/// `three` a copy whose marker is a link and a file named `artidir`, `four`
/// nothing, `five` a link to another version's app and a link to a skill
/// of the user's own, and `six` a link to an app that is gone.
fn homes(s: &Scratch) {
    let app = |name: &str| format!("{name}.app/Contents/Resources/skills/artidir");
    s.file(&format!("{}/artidir-skill.json", app("this")), CURRENT);
    s.file(&format!("{}/artidir-skill.json", app("other")), OTHER);
    s.file("mine/artidir/SKILL.md", "# mine\n");
    let link = |to: &str, home_place: &str| {
        let place = s.path.join("home").join(home_place);
        fs::create_dir_all(&place).unwrap();
        std::os::unix::fs::symlink(s.path.join(to), place.join("artidir")).unwrap();
    };
    link(&app("this"), "one/.claude/skills");
    link(&app("other"), "five/.agents/skills");
    link("mine/artidir", "five/.claude/skills");
    link(&app("gone"), "six/.agents/skills");
    s.file("home/one/.agents/skills/artidir/SKILL.md", "# artidir\n");
    s.file(
        "home/one/.agents/skills/artidir/artidir-skill.json",
        CURRENT,
    );
    s.file("home/one/.claude/skills/other/SKILL.md", "# other\n");
    s.file("home/two/.agents/skills/artidir/artidir-skill.json", OTHER);
    s.file("home/two/.claude/skills/artidir/SKILL.md", "# mine\n");
    s.file("home/three/.agents/skills/artidir/real.json", CURRENT);
    std::os::unix::fs::symlink(
        "real.json",
        s.path
            .join("home/three/.agents/skills/artidir/artidir-skill.json"),
    )
    .unwrap();
    s.file("home/three/.claude/skills/artidir", "not a folder");
    fs::create_dir_all(s.path.join("home/four")).unwrap();
}

#[test]
fn each_place_agents_read_skills_from_shows_artidirs_skill_and_nothing_is_written() {
    let s = Scratch::new();
    homes(&s);
    let before = tree(&s.path);
    let skills = |home: &str| -> (Value, Vec<(String, String, String)>) {
        let report = doctor(
            &ctx(),
            &s.path.join("state"),
            &s.path.join("default"),
            Some(&s.path.join("home").join(home)),
        );
        let value = serde_json::to_value(&report).unwrap();
        let issues = report
            .issues
            .iter()
            .filter(|i| i.code.starts_with("skill_"))
            .map(|i| (i.code.clone(), i.severity.clone(), i.at.clone().unwrap()))
            .collect();
        (value["skills"].clone(), issues)
    };
    let issue = |code: &str, severity: &str, at: &str| {
        (code.to_owned(), severity.to_owned(), at.to_owned())
    };

    let (one, issues) = skills("one");
    assert_eq!(
        one,
        json!([{ "place": "agents", "state": "current" }, { "place": "claude", "state": "current" }]),
        "a link to the skill in an app is read where it leads"
    );
    assert!(issues.is_empty());

    let (two, issues) = skills("two");
    assert_eq!(
        two,
        json!([{ "place": "agents", "state": "stale" }, { "place": "claude", "state": "unmanaged" }])
    );
    assert_eq!(
        issues,
        [
            issue("skill_stale", "warning", "/skills/0"),
            issue("skill_unmanaged", "advisory", "/skills/1")
        ]
    );

    let (three, _) = skills("three");
    assert_eq!(
        three,
        json!([{ "place": "agents", "state": "unmanaged" }, { "place": "claude", "state": "unmanaged" }]),
        "a marker that is a link, and a file named artidir, are not artidir's"
    );

    let (five, issues) = skills("five");
    assert_eq!(
        five,
        json!([{ "place": "agents", "state": "stale" }, { "place": "claude", "state": "unmanaged" }]),
        "a link leads to another version, or to a skill that is not artidir's"
    );
    assert_eq!(
        issues,
        [
            issue("skill_stale", "warning", "/skills/0"),
            issue("skill_unmanaged", "advisory", "/skills/1")
        ]
    );

    let (six, _) = skills("six");
    assert_eq!(
        six,
        json!([{ "place": "agents", "state": "absent" }, { "place": "claude", "state": "absent" }]),
        "a link to an app that was moved or removed installs nothing"
    );

    let (four, issues) = skills("four");
    assert_eq!(
        four,
        json!([{ "place": "agents", "state": "absent" }, { "place": "claude", "state": "absent" }])
    );
    assert!(issues.is_empty(), "an absent skill is no issue");

    let none = doctor(&ctx(), &s.path.join("state"), &s.path.join("default"), None);
    assert!(
        none.skills.is_empty(),
        "without a home folder there is no place to look"
    );
    assert_eq!(tree(&s.path), before, "read-only");
}

#[test]
fn the_report_is_what_its_schema_says() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../../spec/schemas/doctor.v1.schema.json"
    ))
    .unwrap();
    let s = Scratch::new();
    machine(&s);
    homes(&s);
    let full = doctor(
        &ctx(),
        &s.path.join("state"),
        &s.path.join("default"),
        Some(&s.path.join("home/one")),
    );
    let fresh = Scratch::new();
    let empty = doctor(
        &ctx(),
        &fresh.path.join("state"),
        &fresh.path.join("default"),
        Some(&fresh.path.join("home")),
    );
    for report in [full, empty] {
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(
            departures(&schema["$defs"], &schema, &value, ""),
            Vec::<String>::new()
        );
    }
    let mut wrong = serde_json::to_value(doctor(
        &ctx(),
        &s.path.join("state"),
        &s.path.join("default"),
        None,
    ))
    .unwrap();
    wrong["sources"][0]["temporary"][0]["path"] = json!("/somewhere");
    wrong["watch"]["backend"] = json!("kqueue");
    assert_eq!(
        departures(&schema["$defs"], &schema, &wrong, ""),
        [
            "/sources/0/temporary/0/path: not in the schema",
            "/watch/backend: \"kqueue\" is not one of [String(\"fsevents\"), String(\"inotify\")]"
        ],
        "the check itself finds what departs"
    );
}

#[test]
fn inotify_limits_below_what_artidir_may_ask_for_are_warned_of() {
    let ample = SystemLimits {
        max_user_watches: 8192,
        max_user_instances: 128,
    };
    assert!(watch_issues(None, 3).is_empty(), "FSEvents has none");
    assert!(watch_issues(Some(ample), 3).is_empty());
    let few_watches = SystemLimits {
        max_user_watches: WATCH_MAX_PATHS - 1,
        ..ample
    };
    let at: Vec<Option<String>> = watch_issues(Some(few_watches), 3)
        .into_iter()
        .map(|i| i.at)
        .collect();
    assert_eq!(at, [Some("/watch/system/maxUserWatches".to_owned())]);
    let few_instances = SystemLimits {
        max_user_instances: 2,
        ..ample
    };
    let issues = watch_issues(Some(few_instances), 3);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].code, "watch_limit_low");
    assert_eq!(issues[0].severity, "warning");
    assert_eq!(
        issues[0].at.as_deref(),
        Some("/watch/system/maxUserInstances")
    );
}

/// The folders a report names in its first source whose entry is a link
/// the core does not follow, and how many more there are.
fn entry_links(report: &Value) -> (Vec<String>, u64) {
    let source = &report["sources"][0];
    let named = source["entryLinks"]
        .as_array()
        .map(|a| a.iter().map(|f| f.as_str().unwrap().to_owned()).collect())
        .unwrap_or_default();
    (named, source["entryLinksMore"].as_u64().unwrap_or(0))
}

#[test]
fn a_source_names_at_most_entry_links_max_folders_whose_entry_is_a_link_and_counts_the_rest() {
    let s = Scratch::new();
    let max = crate::limits::as_usize::ENTRY_LINKS_MAX;
    for i in 0..max + 2 {
        s.dir(&format!("root/apps/a{i:02}"));
        s.symlink(&format!("root/apps/a{i:02}/app.html"), "missing.html");
    }
    s.file("root/apps/w/app.html", "<p>w</p>");
    let report = doctor(&ctx(), &s.path.join("state"), &s.root_path(), None);
    let value = serde_json::to_value(&report).unwrap();
    let (named, more) = entry_links(&value);
    let first: Vec<String> = (0..max).map(|i| format!("apps/a{i:02}")).collect();
    assert_eq!(named, first, "in rel order, the first ones");
    assert_eq!(more, 2);
    let at: Vec<&str> = value["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == "entry_link")
        .map(|i| i["at"].as_str().unwrap())
        .collect();
    assert_eq!(at, ["/sources/0/entryLinks"], "one issue for the source");
}

#[test]
fn a_sources_top_whose_entry_is_a_link_is_named_as_its_top() {
    for to in ["missing.html", "../outside.html"] {
        let s = Scratch::new();
        s.file("outside.html", "<p>o</p>");
        s.file("root/notes/a.md", "a");
        s.symlink("root/app.html", to);
        let report = doctor(&ctx(), &s.path.join("state"), &s.root_path(), None);
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(entry_links(&value), (vec![".".to_owned()], 0), "{to}");
    }
}

#[test]
fn a_source_without_such_a_folder_says_nothing_of_entry_links() {
    let s = Scratch::new();
    machine(&s);
    let report = doctor(&ctx(), &s.path.join("state"), &s.path.join("default"), None);
    let value = serde_json::to_value(&report).unwrap();
    for source in value["sources"].as_array().unwrap() {
        assert!(source.get("entryLinks").is_none());
        assert!(source.get("entryLinksMore").is_none());
    }
}

/// Each issue that says a start would stop carries the hint that start's
/// refusal gives, taken where the start takes it, and no other issue
/// carries one (`spec/cli.md` §2.1).
fn hints_are_the_starts(issues: &[crate::report::ReportIssue]) {
    use crate::rpc::ConfigError;
    for issue in issues {
        let start = match issue.code.as_str() {
            "state_unopened" => ConfigError::State.hint(),
            _ => None,
        };
        assert_eq!(issue.hint.as_deref(), start, "{}", issue.code);
    }
}

/// Doctor and a core's start judge machine state's folder alike, by
/// `prefs::state_folder` (`spec/cli.md` §2.1). Where nothing is at its
/// path, the start makes it, and doctor says it is absent; where it
/// opens, the start starts. Where something is there that does not open
/// as a folder that can be searched — a file in its place, or a
/// folder that may be read but not searched, or searched but not read —
/// the start fails, the machine-state folder cannot be opened, and doctor
/// says `state_unopened`, with the start's hint, and nothing in the folder
/// the start never reaches. Doctor writes nothing.
#[test]
fn the_report_and_a_start_judge_machine_state_alike() {
    use crate::prefs::{StateFolder, state_folder};
    use crate::rpc::{Config, ConfigError, Dispatcher, SourceConfig};
    use std::os::unix::fs::PermissionsExt;
    // What the judgement, doctor, and a start find on machine state as
    // `setup` leaves it, its folder's mode `shut` while each looks.
    let judged = |setup: &dyn Fn(&Scratch), shut: Option<u32>| {
        let s = Scratch::new();
        s.dir("default");
        s.dir("root");
        setup(&s);
        let state = s.path.join("state");
        let mode = |mode| fs::set_permissions(&state, fs::Permissions::from_mode(mode)).unwrap();
        let close = || shut.map(mode);
        let open = || shut.is_some().then(|| mode(0o755));
        let before = tree(&s.path);
        close();
        let folder = match state_folder(&ctx(), &state) {
            StateFolder::Absent => "absent",
            StateFolder::Opens(_) => "opens",
            StateFolder::Unopened => "unopened",
        };
        let report = doctor(&ctx(), &state, &s.path.join("default"), None);
        open();
        assert_eq!(tree(&s.path), before, "doctor writes nothing");
        close();
        let started = Dispatcher::new(Config {
            sources: vec![SourceConfig {
                id: "main".into(),
                root: s.path.join("root"),
            }],
            state: Some(state.clone()),
            workspace: None,
        })
        .map(drop);
        open();
        hints_are_the_starts(&report.issues);
        let unopened: Vec<String> = report
            .issues
            .iter()
            .filter(|i| i.code == "state_unopened")
            .map(|i| i.severity.clone())
            .collect();
        let stops = started == Err(ConfigError::State);
        assert_eq!(
            stops,
            !unopened.is_empty(),
            "{:?} {started:?}",
            report.issues
        );
        assert_eq!(stops, folder == "unopened", "{folder} {started:?}");
        let looked_inside = report
            .issues
            .iter()
            .any(|i| i.at.as_deref() == Some("/state") && !i.code.starts_with("state_"));
        (
            folder,
            unopened,
            report.state.present,
            looked_inside,
            started,
        )
    };
    let nothing = |_: &Scratch| {};
    let a_folder = |s: &Scratch| s.dir("state");
    let a_file = |s: &Scratch| s.file("state", "x");
    assert_eq!(
        judged(&nothing, None),
        ("absent", Vec::new(), false, false, Ok(())),
        "the start makes it"
    );
    assert_eq!(judged(&a_folder, None).0, "opens");
    assert_eq!(judged(&a_folder, None).4, Ok(()));
    assert_eq!(
        judged(&a_file, None),
        (
            "unopened",
            vec!["error".to_owned()],
            true,
            false,
            Err(ConfigError::State)
        ),
        "a file in its place"
    );

    // The system refuses: root passes it.
    let s = Scratch::new();
    if !crate::testing::permissions_refuse(&s, "the_report_and_a_start_judge_machine_state_alike") {
        return;
    }
    for (shut, what) in [(0o600, "read, not searched"), (0o300, "searched, not read")] {
        assert_eq!(
            judged(&a_folder, Some(shut)),
            (
                "unopened",
                vec!["error".to_owned()],
                true,
                false,
                Err(ConfigError::State)
            ),
            "{what}"
        );
    }
}
