use super::{SEEDS, SEEDS_FILE, Seed, seed};
use crate::fsroot::Root;
use crate::prefs::SETTINGS;
use crate::refs::{Rel, SourceId};
use crate::testing::{Scratch, ctx};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const GUIDE: Seed = Seed {
    rel: "GUIDE.md",
    files: &[("GUIDE.md", b"guide\n")],
};
const APP: Seed = Seed {
    rel: "apps/demo",
    files: &[
        ("apps/demo/app.html", b"<p>demo</p>"),
        ("apps/demo/data/state.json", b"{}\n"),
    ],
};
const NOTES: Seed = Seed {
    rel: "notes",
    files: &[("notes/a.md", b"# a\n"), ("notes/deep/b.md", b"b\n")],
};
const ALL: &[Seed] = &[GUIDE, APP, NOTES];

fn state(s: &Scratch) -> Root {
    s.dir("state");
    let id = SourceId::parse("state").unwrap();
    Root::open(&ctx(), id, &s.path.join("state")).unwrap()
}

/// Seeds the scratch's `root/` with `seeds`.
fn run(s: &Scratch, seeds: &[Seed]) -> Vec<String> {
    seed(&ctx(), &state(s), &s.root(), &s.root_path(), seeds)
}

/// What `seeds.json` records for the folder at `path`.
fn recorded(s: &Scratch, path: &Path) -> Vec<String> {
    let text = s.text(&format!("state/{SEEDS_FILE}")).unwrap_or_default();
    let seeds: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    seeds["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| w["root"].as_str() == path.to_str())
        .flat_map(|w| w["seeded"].as_array().cloned().unwrap_or_default())
        .map(|rel| rel.as_str().unwrap().to_owned())
        .collect()
}

fn examples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples")
}

/// Every file below `folder` but hidden ones, by its rel from `below`.
fn files_under(folder: &Path, below: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap().to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            files_under(&path, below, out);
        } else {
            let rel = path.strip_prefix(below).unwrap().to_string_lossy();
            out.insert(rel.replace('\\', "/"), std::fs::read(&path).unwrap());
        }
    }
}

#[test]
fn the_seed_is_the_examples_folder_as_it_is_but_its_readme() {
    let dir = examples_dir();
    let mut on_disk = BTreeMap::new();
    files_under(&dir, &dir, &mut on_disk);
    assert!(
        on_disk.remove("README.md").is_some(),
        "the folder's own guide"
    );
    let mut embedded = BTreeMap::new();
    for seed in SEEDS {
        for (rel, bytes) in seed.files {
            assert!(
                embedded.insert((*rel).to_owned(), bytes.to_vec()).is_none(),
                "{rel} twice"
            );
        }
    }
    assert_eq!(
        embedded.keys().collect::<Vec<_>>(),
        on_disk.keys().collect::<Vec<_>>(),
        "every file of examples/ but README.md, and only those"
    );
    assert!(embedded == on_disk, "the embedded bytes are the files'");

    let rels: BTreeSet<&str> = SEEDS.iter().map(|s| s.rel).collect();
    assert_eq!(rels.len(), SEEDS.len());
    for seed in SEEDS {
        let rel = Rel::parse(seed.rel).unwrap();
        let segments: Vec<&str> = rel.segments().collect();
        assert!(
            matches!(segments.as_slice(), [_] | ["apps", _]),
            "{}: a path at the root, or one app in apps/",
            seed.rel
        );
        assert!(segments.iter().all(|s| !s.starts_with('.')), "{}", seed.rel);
        for (file, _) in seed.files {
            let file = Rel::parse(file).unwrap();
            assert!(file.is_within(&rel), "{file} belongs to {}", seed.rel);
        }
        for other in SEEDS.iter().filter(|o| o.rel != seed.rel) {
            let other = Rel::parse(other.rel).unwrap();
            assert!(!rel.is_within(&other), "{} is inside {other}", seed.rel);
        }
    }
}

#[test]
fn every_seeded_app_passes_the_check_with_no_issue() {
    let apps: Vec<(String, PathBuf)> = SEEDS
        .iter()
        .filter(|s| s.rel.starts_with("apps/"))
        .map(|s| (s.rel.to_owned(), examples_dir().join(s.rel)))
        .collect();
    assert_eq!(
        apps.iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "apps/tasks",
            "apps/budget",
            "apps/morning-paper",
            "apps/before-renewal",
            "apps/trade-cards",
            "apps/track-notes",
            "apps/artivaults"
        ],
        "the examples of examples/README.md"
    );
    let report = crate::report::check(&ctx(), &apps).unwrap();
    for result in &report.results {
        let app = result.artifacts.iter().find(|a| a.rel == ".").unwrap();
        assert_eq!(app.kind, "app", "{}", result.root);
        assert_eq!(
            app.manifest.as_ref().unwrap().state,
            "valid",
            "{}",
            result.root
        );
        assert!(app.issues.is_empty(), "{}: {:?}", result.root, app.issues);
    }
    assert_eq!(
        report.summary.errors + report.summary.warnings + report.summary.advisories,
        0
    );
}

/// A seeded app's page names the language of its words, as every
/// template's does, so the system reads it aloud, hyphenates, and picks its
/// fonts as that language.
#[test]
fn every_seeded_app_names_its_language() {
    let pages: Vec<(&str, &str)> = SEEDS
        .iter()
        .filter(|s| s.rel.starts_with("apps/"))
        .flat_map(|s| s.files.iter())
        .filter(|(rel, _)| rel.ends_with("/app.html"))
        .map(|(rel, bytes)| (*rel, std::str::from_utf8(bytes).unwrap()))
        .collect();
    assert_eq!(pages.len(), 7, "an entry for each seeded app");
    for (rel, page) in pages {
        assert!(page.contains("<html lang=\"en\">"), "{rel}");
    }
}

/// A seeded paper shows a request answered and asks nothing of an agent: no
/// file waits in its outbox, where one would cost a run on work nobody asked
/// for, no question waits for the user, and each request it shows is done,
/// with the brief its receipt names.
#[test]
fn no_seeded_request_waits_for_an_agent() {
    let seeded: BTreeMap<&str, &[u8]> =
        SEEDS.iter().flat_map(|s| s.files.iter().copied()).collect();
    for rel in seeded.keys() {
        assert!(
            !rel.contains("/data/outbox/") && !rel.ends_with("/data/waiting.json"),
            "{rel}"
        );
    }
    let items = |file: &str| -> Vec<Value> {
        let file = format!("apps/morning-paper/data/{file}");
        let held: Value = serde_json::from_slice(seeded[file.as_str()]).unwrap();
        held["items"].as_array().unwrap().clone()
    };
    let (requests, receipts) = (items("requests.json"), items("receipts.json"));
    assert!(!requests.is_empty(), "the paper is seeded with a request");
    for request in requests {
        let receipt = receipts.iter().find(|r| r["id"] == request["id"]).unwrap();
        assert_eq!(receipt["status"], "done", "{request}");
        let brief = format!("apps/morning-paper/{}", receipt["note"].as_str().unwrap());
        assert!(seeded.contains_key(brief.as_str()), "{brief}");
    }
}

/// The first word after each `artidir ` a reader would run: in inline code
/// and at the start of a line inside a code block.
fn commands(text: &str) -> BTreeSet<String> {
    let verb = |rest: &str| -> Option<String> {
        let word: String = rest
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || *c == '-')
            .collect();
        (!word.is_empty()).then_some(word)
    };
    let mut found: BTreeSet<String> = text.split("`artidir ").skip(1).filter_map(verb).collect();
    let mut in_block = false;
    for line in text.lines() {
        if line.starts_with("```") {
            in_block = !in_block;
        } else if in_block {
            found.extend(line.strip_prefix("artidir ").and_then(verb));
        }
    }
    found
}

#[test]
fn the_workspace_guide_points_coding_agents_to_the_cli_and_names_only_its_verbs() {
    let guide = SEEDS.iter().find(|s| s.rel == "AGENTS.md").unwrap();
    let text = std::str::from_utf8(guide.file().unwrap()).unwrap();
    let named = commands(text);
    for verb in ["contract", "scaffold", "check", "open", "logs"] {
        assert!(named.contains(verb), "the guide names `artidir {verb}`");
    }
    let cli = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec/cli.md"))
        .unwrap();
    let verbs: BTreeSet<String> = cli
        .lines()
        .filter_map(|line| line.strip_prefix("| `artidir "))
        .filter_map(|rest| rest.split([' ', '`']).next().map(str::to_owned))
        .collect();
    assert!(verbs.contains("scaffold") && verbs.contains("logs"));
    let unknown: Vec<&String> = named.difference(&verbs).collect();
    assert!(
        unknown.is_empty(),
        "not verbs of spec/cli.md §1: {unknown:?}"
    );
    for template in crate::templates::TEMPLATES.iter().map(|t| t.name) {
        assert!(text.contains(&format!("`{template}`")), "names {template}");
    }
}

#[test]
fn each_seed_is_published_whole_then_recorded_and_seeding_again_changes_nothing() {
    let s = Scratch::new();
    assert_eq!(run(&s, ALL), ["GUIDE.md", "apps/demo", "notes"]);
    assert_eq!(s.text("root/GUIDE.md").as_deref(), Some("guide\n"));
    assert_eq!(
        s.text("root/apps/demo/app.html").as_deref(),
        Some("<p>demo</p>")
    );
    assert_eq!(
        s.text("root/apps/demo/data/state.json").as_deref(),
        Some("{}\n")
    );
    assert_eq!(s.text("root/notes/deep/b.md").as_deref(), Some("b\n"));
    assert_eq!(
        s.names("root"),
        ["GUIDE.md", "apps", "notes"],
        "nothing staged is left"
    );
    assert_eq!(s.names("root/apps"), ["demo"]);
    assert_eq!(
        recorded(&s, &s.root_path()),
        ["GUIDE.md", "apps/demo", "notes"]
    );

    let before = s.text("state/seeds.json");
    assert!(run(&s, ALL).is_empty(), "idempotent");
    assert_eq!(s.text("state/seeds.json"), before, "and nothing is written");
}

#[test]
fn what_already_has_a_seed_s_path_stays_as_it_is_and_is_never_merged_into() {
    let s = Scratch::new();
    s.file("root/GUIDE.md", "mine\n");
    s.file("root/notes/mine.md", "mine\n");
    s.file("root/apps/demo/app.html", "<p>mine</p>");
    assert!(run(&s, ALL).is_empty());
    assert_eq!(s.text("root/GUIDE.md").as_deref(), Some("mine\n"));
    assert_eq!(s.names("root/notes"), ["mine.md"], "nothing merged into it");
    assert_eq!(s.names("root/apps/demo"), ["app.html"]);
    assert_eq!(
        s.text("root/apps/demo/app.html").as_deref(),
        Some("<p>mine</p>")
    );
    assert_eq!(
        recorded(&s, &s.root_path()),
        ["GUIDE.md", "apps/demo", "notes"],
        "remembered, so a path the user had is never seeded later"
    );
    std::fs::remove_dir_all(s.path.join("root/notes")).unwrap();
    assert!(run(&s, ALL).is_empty());
    assert!(!s.exists("root/notes"));
}

#[test]
fn an_app_is_seeded_beside_the_user_s_own_and_its_folder_is_made_when_absent() {
    let s = Scratch::new();
    s.file("root/apps/mine/app.html", "<p>mine</p>");
    assert_eq!(run(&s, &[APP]), ["apps/demo"]);
    assert_eq!(s.names("root/apps"), ["demo", "mine"]);
    assert_eq!(
        s.text("root/apps/mine/app.html").as_deref(),
        Some("<p>mine</p>")
    );

    let fresh = Scratch::new();
    assert_eq!(run(&fresh, &[APP]), ["apps/demo"]);
    assert_eq!(fresh.names("root"), ["apps"]);
}

#[test]
fn a_seed_the_user_deleted_is_never_made_again_and_a_new_one_tops_the_workspace_up() {
    let s = Scratch::new();
    assert_eq!(run(&s, &[GUIDE]), ["GUIDE.md"]);
    std::fs::remove_file(s.path.join("root/GUIDE.md")).unwrap();
    assert_eq!(
        run(&s, ALL),
        ["apps/demo", "notes"],
        "a later version's seeds only"
    );
    assert!(!s.exists("root/GUIDE.md"));
    std::fs::remove_dir_all(s.path.join("root/apps/demo")).unwrap();
    assert!(run(&s, ALL).is_empty());
    assert!(!s.exists("root/apps/demo"));
}

#[test]
fn each_workspace_folder_keeps_a_record_of_its_own() {
    let s = Scratch::new();
    s.dir("other");
    let other_path = s.path.join("other");
    let other = Root::open(&ctx(), SourceId::main(), &other_path).unwrap();
    assert_eq!(run(&s, ALL).len(), 3);
    std::fs::remove_file(s.path.join("root/GUIDE.md")).unwrap();
    assert_eq!(
        seed(&ctx(), &state(&s), &other, &other_path, ALL),
        ["GUIDE.md", "apps/demo", "notes"],
        "another folder is seeded whole"
    );
    assert!(run(&s, ALL).is_empty(), "the first still remembers");
    assert!(!s.exists("root/GUIDE.md"));
    assert_eq!(recorded(&s, &other_path).len(), 3);
}

#[test]
fn a_seeds_json_that_does_not_parse_seeds_nothing_and_is_left_as_it_is() {
    let pad = "x".repeat(usize::try_from(SETTINGS.value).unwrap());
    let too_large = format!("{{ \"version\": 1, \"pad\": \"{pad}\" }}");
    for bad in [
        "not json",
        r#"{ "version": 2 }"#,
        r#"{ "version": 1, "workspaces": "all" }"#,
        too_large.as_str(),
    ] {
        let s = Scratch::new();
        s.file("state/seeds.json", bad);
        assert!(run(&s, ALL).is_empty());
        assert!(s.names("root").is_empty(), "nothing seeded");
        assert!(
            s.text("state/seeds.json").as_deref() == Some(bad),
            "never overwritten"
        );
    }
    let folder = Scratch::new();
    folder.dir("state/seeds.json");
    assert!(run(&folder, ALL).is_empty());
    assert!(folder.names("root").is_empty());
}

#[test]
fn links_are_never_followed_out_of_the_workspace_nor_written_over() {
    let s = Scratch::new();
    s.file("outside/GUIDE.md", "outside\n");
    s.dir("outside/apps");
    s.symlink("root/GUIDE.md", s.path.join("outside/GUIDE.md"));
    s.symlink("root/apps", "../outside/apps");
    s.symlink("root/notes", "nowhere");
    assert!(run(&s, ALL).is_empty());
    assert_eq!(s.text("outside/GUIDE.md").as_deref(), Some("outside\n"));
    assert!(
        s.names("outside/apps").is_empty(),
        "nothing written through a link"
    );
    let notes = std::fs::symlink_metadata(s.path.join("root/notes")).unwrap();
    assert!(notes.file_type().is_symlink(), "a link to nothing stays");
    assert_eq!(s.names("root"), ["GUIDE.md", "apps", "notes"]);
}

#[test]
fn a_seed_that_fails_is_tried_again_the_next_time() {
    let s = Scratch::new();
    s.file("root/apps", "a file where the apps folder goes\n");
    assert_eq!(run(&s, ALL), ["GUIDE.md", "notes"]);
    assert_eq!(recorded(&s, &s.root_path()), ["GUIDE.md", "notes"]);
    std::fs::remove_file(s.path.join("root/apps")).unwrap();
    assert_eq!(run(&s, ALL), ["apps/demo"]);
    assert_eq!(
        recorded(&s, &s.root_path()),
        ["GUIDE.md", "notes", "apps/demo"]
    );
}

#[test]
fn members_a_later_version_adds_to_seeds_json_are_kept() {
    let s = Scratch::new();
    let root = s.root_path();
    s.file(
        "state/seeds.json",
        &serde_json::json!({
            "version": 1,
            "later": true,
            "workspaces": [{ "root": root, "seeded": ["GUIDE.md"], "note": "kept" }],
        })
        .to_string(),
    );
    assert_eq!(run(&s, ALL), ["apps/demo", "notes"]);
    let seeds: Value = serde_json::from_str(&s.text("state/seeds.json").unwrap()).unwrap();
    assert_eq!(seeds["later"], true);
    assert_eq!(seeds["workspaces"][0]["note"], "kept");
    assert_eq!(recorded(&s, &root), ["GUIDE.md", "apps/demo", "notes"]);
}
