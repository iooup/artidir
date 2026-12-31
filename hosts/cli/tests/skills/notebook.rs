//! The notebook create-app makes: `examples/create-app/product-studies`.

use super::common::{artidir_in_repo, repo, text};
use super::{assert_clean_app, copy_dir, files, json_file, scratch};

const NOTEBOOK: &str = ".agents/skills/artidir/examples/create-app/product-studies";

/// The notebook example is the `notebook` template as create-app's command
/// makes it, its brief written and its first files added: the template's
/// page, a manifest that says what it is for, its brief under its name,
/// every file in `data/` named by its day — a study's sources in a file
/// beside it, not rows added to a file every study shares — and a page
/// that stands alone.
#[test]
fn the_notebook_example_is_the_template_with_its_brief_and_dated_files() {
    let s = scratch();
    let task =
        std::fs::read_to_string(repo().join(".agents/skills/artidir/create-app.md")).unwrap();
    let make = task
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("artidir scaffold notebook") && !line.contains("--dry-run"))
        .expect("the command that makes a notebook");
    let args: Vec<String> = shell_words(make.trim_start_matches("artidir "))
        .into_iter()
        .map(|word| word.replace("~/ArtidirSpace/", ""))
        .collect();
    let made = s.artidir(&args.iter().map(String::as_str).collect::<Vec<_>>(), "");
    assert_eq!(made.status.code(), Some(0), "{}", text(&made.stderr));
    let scaffolded = files(&s.0.join("ws/apps/product-studies"));
    let example = files(&repo().join(NOTEBOOK));
    assert_eq!(
        example["app.html"], scaffolded["app.html"],
        "its page needs no change"
    );
    assert_ne!(
        example["arti.json"], scaffolded["arti.json"],
        "its manifest says what it is for"
    );
    let manifest = json_file(&repo().join(NOTEBOOK).join("arti.json"));
    assert_eq!(manifest["name"], "Product studies");
    assert!(manifest["desc"].as_str().is_some_and(|d| !d.is_empty()));

    assert_clean_app(
        &artidir_in_repo(&["check", NOTEBOOK, "--strict", "--json"]),
        NOTEBOOK,
    );
    let readme = std::fs::read_to_string(repo().join(NOTEBOOK).join("README.md")).unwrap();
    let mut lines = readme.lines();
    assert_eq!(
        lines.next(),
        Some("# Product studies"),
        "the heading that names it"
    );
    assert_eq!(lines.next(), Some(""));
    assert!(
        lines.next().is_some_and(|l| l.starts_with("What we learn")),
        "its brief, the first section"
    );

    let dated = |name: &str| {
        let b = name.as_bytes();
        b.len() > 11
            && b[..10].iter().enumerate().all(|(i, c)| {
                if i == 4 || i == 7 {
                    *c == b'-'
                } else {
                    c.is_ascii_digit()
                }
            })
            && b[10] == b'-'
    };
    let data = repo().join(NOTEBOOK).join("data");
    let added = files(&data);
    for rel in added.keys() {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        assert!(dated(name), "data/{rel} begins with its day");
    }
    let studies: Vec<&String> = added.keys().filter(|rel| rel.ends_with(".html")).collect();
    assert!(!studies.is_empty(), "a study as a page");
    for study in studies {
        let sources = format!("{}-sources.md", study.trim_end_matches(".html"));
        assert!(
            added.contains_key(&sources),
            "the sources of {study} are beside it"
        );
    }
    let page = std::fs::read_to_string(data.join("studies/2026-10-08-notes-apps.html")).unwrap();
    assert!(page.contains(r#"<meta name="color-scheme" content="light dark">"#));
    for remote in ["<link", "src=\"http", "@import"] {
        assert!(!page.contains(remote), "the page stands alone: {remote}");
    }
}

/// An agent adds to a notebook as the task says: `artidir put` by its Ref,
/// with `--create` and `--by`, makes the folders a file needs inside
/// `data/`, and never writes over a file that is there.
#[test]
fn an_agent_adds_a_file_to_a_notebook_through_the_door() {
    let s = scratch();
    copy_dir(&repo().join(NOTEBOOK), &s.0.join("ws/apps/product-studies"));
    let note = "main:apps/product-studies/data/reviews/2026-10-13-week.md";
    let put = s.artidir(
        &["put", note, "--create", "--by", "research-agent"],
        "# The week\n",
    );
    assert_eq!(put.status.code(), Some(0), "{}", text(&put.stderr));
    assert_eq!(
        std::fs::read_to_string(
            s.0.join("ws/apps/product-studies/data/reviews/2026-10-13-week.md")
        )
        .unwrap(),
        "# The week\n"
    );
    let again = s.artidir(
        &["put", note, "--create", "--by", "research-agent"],
        "# Another\n",
    );
    assert_ne!(
        again.status.code(),
        Some(0),
        "never over a file that is there"
    );
    assert_eq!(
        std::fs::read_to_string(
            s.0.join("ws/apps/product-studies/data/reviews/2026-10-13-week.md")
        )
        .unwrap(),
        "# The week\n"
    );
}

/// Words of a shell command line: spaces part them, double quotes hold
/// them together.
fn shell_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' if !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}
