//! The reading list through a creation, a change, and a fix: the worked
//! examples of create-app, change-app, and fix-app.

use super::common::{artidir_in_repo, repo, text};
use super::{
    CREATED, assert_clean_app, assert_keeps_the_templates_patterns, files, json_file, scratch,
    shelves,
};
use serde_json::{Value, json};

const CHANGED: &str = ".agents/skills/artidir/examples/change-app/reading";
const BROKEN: &str = ".agents/skills/artidir/examples/fix-app/reading-broken";
/// The broken app fixed is the change done with care.
const FIXED: &str = CHANGED;

#[test]
fn each_example_is_an_app_that_checks_clean() {
    for dir in [CREATED, CHANGED, BROKEN] {
        assert_clean_app(&artidir_in_repo(&["check", dir, "--strict", "--json"]), dir);
        assert_keeps_the_templates_patterns(dir);
    }
}

#[test]
fn the_created_reading_list_is_the_board_template_shaped_to_the_request() {
    // Step 3 of create-app, over a scratch workspace.
    let s = scratch();
    let made = s.artidir(
        &["scaffold", "board", "apps/reading", "--name", "Reading"],
        "",
    );
    assert_eq!(made.status.code(), Some(0), "{}", text(&made.stderr));
    let scaffolded = files(&s.0.join("ws/apps/reading"));
    let example = files(&repo().join(CREATED));
    assert_eq!(
        example.keys().collect::<Vec<_>>(),
        scaffolded.keys().collect::<Vec<_>>(),
        "the template's files, no more and no fewer"
    );
    assert_eq!(
        example["schemas/board.v1.json"], scaffolded["schemas/board.v1.json"],
        "a shelf is a column and a book a card: the data keeps the template's shape"
    );
    for shaped in ["app.html", "arti.json", "data/board.json", "README.md"] {
        assert_ne!(
            example[shaped], scaffolded[shaped],
            "{shaped} says what it is for"
        );
    }
    // The page is the template's but for the words that say what it is
    // for, so what the template gains, the example gains too.
    let lines = |bytes: &[u8]| -> Vec<String> { text(bytes).lines().map(str::to_owned).collect() };
    let (template, page) = (lines(&scaffolded["app.html"]), lines(&example["app.html"]));
    let reworded: Vec<&str> = template
        .iter()
        .filter(|line| !page.contains(line))
        .map(|line| line.trim())
        .collect();
    assert_eq!(
        reworded,
        [
            "--accent: light-dark(#3f4fd8, #9ba3f5);",
            r#"<p class="muted">Add a card with Return; move it along with the arrows.</p>"#,
            r#"{ id: "next", title: "Next", cards: [] },"#,
            r#"{ id: "doing", title: "Doing", cards: [] },"#,
            r#"{ id: "done", title: "Done", cards: [] },"#,
            r#"input.placeholder = "Add a card";"#,
            r#"input.setAttribute("aria-label", "New card in " + column.title);"#,
        ],
        "only its words differ from the template's page"
    );

    let manifest = json_file(&repo().join(CREATED).join("arti.json"));
    assert_eq!(manifest["name"], "Reading");
    let contract: Value =
        serde_json::from_slice(&artidir_in_repo(&["contract", "--json"]).stdout).unwrap();
    assert!(
        contract["icons"]
            .as_array()
            .unwrap()
            .contains(&manifest["icon"]),
        "an icon from the contract's list"
    );
    let accent = manifest["accent"].as_str().unwrap();
    assert!(accent.len() == 7 && accent.starts_with('#'), "{accent}");

    let board = json_file(&repo().join(CREATED).join("data/board.json"));
    assert_eq!(
        shelves(&board),
        [
            ("to-read".to_owned(), vec![]),
            ("reading".to_owned(), vec![]),
            ("read".to_owned(), vec![])
        ],
        "three empty shelves to start"
    );
    let entry = std::fs::read_to_string(repo().join(CREATED).join("app.html")).unwrap();
    assert!(
        entry.contains(r#"{ id: "to-read", title: "To read", cards: [] }"#),
        "the page starts from the same shelves when the file is missing"
    );
    assert!(
        entry.contains("console.error("),
        "what it cannot handle reaches `artidir logs`"
    );
}

#[test]
fn the_changed_reading_list_reads_the_books_it_had_as_they_are() {
    let board = json_file(&repo().join(CHANGED).join("data/board.json"));
    let books: Vec<Value> = shelves(&board)
        .into_iter()
        .flat_map(|(_, cards)| cards)
        .collect();
    assert!(books.len() >= 3, "a list in use");
    for book in &books {
        let members: Vec<&String> = book.as_object().unwrap().keys().collect();
        assert_eq!(
            members,
            ["id", "title"],
            "written before the change: no author, no rating"
        );
    }

    // What the created app wrote: its own schema accepts the data as it is.
    let s = scratch();
    let before = s.0.join("ws/apps/before");
    for (rel, bytes) in files(&repo().join(CREATED)) {
        let path = before.join(&rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    std::fs::copy(
        repo().join(CHANGED).join("data/board.json"),
        before.join("data/board.json"),
    )
    .unwrap();
    assert_clean_app(
        &s.artidir(&["check", "apps/before", "--strict", "--json"], ""),
        "the created app with the changed app's data",
    );

    // The change only adds: the members a card needs are the ones it needed.
    let card = |dir: &str| {
        json_file(&repo().join(dir).join("schemas/board.v1.json"))["properties"]["columns"]["items"]
            ["properties"]["cards"]["items"]
            .clone()
    };
    let (old, new) = (card(CREATED), card(CHANGED));
    assert_eq!(old["required"], new["required"]);
    assert_eq!(new["properties"]["author"], json!({ "type": "string" }));
    assert_eq!(
        new["properties"]["rating"],
        json!({ "type": "integer", "minimum": 1, "maximum": 5 })
    );
    let entry = std::fs::read_to_string(repo().join(CHANGED).join("app.html")).unwrap();
    assert!(
        entry.contains(r#"typeof card.author === "string""#),
        "a book without an author reads as before"
    );
    assert!(
        entry.contains("author ? { id: newId(), title, author } : { id: newId(), title }"),
        "and the member is written only when set"
    );
}

#[test]
fn the_fix_is_one_line_of_the_entry_and_leaves_the_data_alone() {
    let broken = files(&repo().join(BROKEN));
    let fixed = files(&repo().join(FIXED));
    for (rel, bytes) in &broken {
        if rel != "app.html" {
            assert_eq!(Some(bytes), fixed.get(rel), "{rel}: only the entry changes");
        }
    }
    assert_eq!(broken.len(), fixed.len());

    let lines = |bytes: &[u8]| -> Vec<String> { text(bytes).lines().map(str::to_owned).collect() };
    let (was, is) = (lines(&broken["app.html"]), lines(&fixed["app.html"]));
    let removed: Vec<&String> = was.iter().filter(|l| !is.contains(l)).collect();
    let added: Vec<&String> = is.iter().filter(|l| !was.contains(l)).collect();
    assert_eq!(removed, ["        const author = card.author.trim();"]);
    assert_eq!(
        added,
        [
            "        // Books added before there were authors have none: the member is optional.",
            r#"        const author = typeof card.author === "string" ? card.author.trim() : "";"#
        ]
    );

    // The skill shows the same diff and the log entry that led to it.
    let skill = std::fs::read_to_string(repo().join(".agents/skills/artidir/fix-app.md")).unwrap();
    for line in removed {
        assert!(skill.contains(&format!("-{line}\n")), "{line}");
    }
    for line in added {
        assert!(skill.contains(&format!("+{line}\n")), "{line}");
    }
    assert!(skill.contains("(evaluating 'card.author.trim')"));
}
