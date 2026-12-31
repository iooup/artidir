use super::{TEMPLATES, named};
use crate::ctx::Ctx;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn templates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../templates")
}

fn files_under(folder: &Path, below: &Path, out: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, below, out);
        } else {
            out.insert(
                path.strip_prefix(below)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

#[test]
fn every_template_folder_is_embedded_as_it_is() {
    let dir = templates_dir();
    let mut on_disk: BTreeSet<String> = BTreeSet::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            on_disk.insert(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    let embedded: BTreeSet<String> = TEMPLATES.iter().map(|t| t.name.to_owned()).collect();
    assert_eq!(
        embedded, on_disk,
        "one embedded template per folder of templates/"
    );
    for template in &TEMPLATES {
        let folder = dir.join(template.name);
        let mut files = BTreeSet::new();
        files_under(&folder, &folder, &mut files);
        let listed: BTreeSet<String> = template
            .files
            .iter()
            .map(|(r, _)| (*r).to_owned())
            .collect();
        assert_eq!(
            listed, files,
            "{}: every file, and only those",
            template.name
        );
    }
    assert!(named("list").is_some());
    assert!(
        named("folder").is_none(),
        "a plain folder is scaffold's, not a template"
    );
}

#[test]
fn every_template_passes_the_check_with_no_issue() {
    let folders: Vec<(String, PathBuf)> = TEMPLATES
        .iter()
        .map(|t| (t.name.to_owned(), templates_dir().join(t.name)))
        .collect();
    let report = crate::report::check(&Ctx::background(), &folders).unwrap();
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

/// Save All, asked before a page that is dirty closes, asks the page to
/// save: one that cannot is asked about again, and only Discard closes it.
/// So a template that saves answers (`templates/README.md`).
#[test]
fn a_template_that_saves_saves_when_the_host_asks() {
    for template in TEMPLATES {
        let page = std::str::from_utf8(template.file("app.html").unwrap()).unwrap();
        assert_eq!(
            page.contains("artidir.setDirty("),
            page.contains("artidir.onTeardown("),
            "{}",
            template.name
        );
    }
}

/// An app made from a template is called what its manifest says in its
/// README's first heading, and in its page's `<title>` and heading, which
/// a reader that runs no script shows: never the template's word. The name
/// is written as text, on one line.
#[test]
fn a_template_s_files_say_the_name_the_app_is_given() {
    use super::{Style, scaffold_files};
    for template in TEMPLATES {
        for style in [Style::Bare, Style::Kit] {
            let files =
                scaffold_files(template.name, "Milk & <bread>\nfor\u{7}Sunday", style).unwrap();
            let file = |rel: &str| {
                let (_, bytes) = files.iter().find(|(r, _)| r == rel).unwrap();
                String::from_utf8(bytes.clone()).unwrap()
            };
            let readme = file("README.md");
            assert_eq!(
                readme.lines().next(),
                Some("# Milk & <bread> for Sunday"),
                "{}",
                template.name
            );
            let page = file("app.html");
            let said = "Milk &amp; &lt;bread&gt; for Sunday";
            assert!(
                page.contains(&format!("<title>{said}</title>")),
                "{}",
                template.name
            );
            assert!(
                page.contains(&format!("<h1 id=\"title\">{said}</h1>")),
                "{}",
                template.name
            );
            let word = std::str::from_utf8(template.file("README.md").unwrap())
                .unwrap()
                .lines()
                .next()
                .unwrap()
                .trim_start_matches("# ")
                .to_owned();
            assert!(
                !page.contains(&format!("<title>{word}</title>")),
                "{}",
                template.name
            );
            assert!(
                readme
                    .lines()
                    .skip(1)
                    .eq(std::str::from_utf8(template.file("README.md").unwrap())
                        .unwrap()
                        .lines()
                        .skip(1)),
                "the rest of the README is the template's: {}",
                template.name
            );
        }
    }
}
