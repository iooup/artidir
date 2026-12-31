//! `core/catalog`: manifests read from disk and folders classified.

use super::{data_owners, folder, load_manifest};
use crate::limits::as_usize;
use crate::manifest::{State, code};
use crate::testing::{Scratch, ctx, rel};

fn issues(manifest: &crate::manifest::Manifest) -> Vec<(&'static str, Option<&str>)> {
    manifest
        .issues
        .iter()
        .map(|i| (i.code, i.at.as_deref()))
        .collect()
}

#[test]
fn load_reads_a_folder_s_own_manifest_and_never_follows_a_link() {
    let s = Scratch::new();
    s.file("root/app/arti.json", r#"{ "arti": 2, "name": "App" }"#);
    s.file(
        "root/other/secret.json",
        r#"{ "arti": 2, "name": "Secret" }"#,
    );
    s.symlink("root/linked/arti.json", "../other/secret.json");
    s.dir("root/none");
    s.dir("root/dir/arti.json");
    let root = s.root();
    let open = |r: &str| root.open_dir(&ctx(), &rel(r)).unwrap();
    let loaded = load_manifest(&ctx(), &open("app")).unwrap();
    assert_eq!(loaded.manifest.name.as_deref(), Some("App"));
    assert_eq!(
        loaded.revision.unwrap().to_string(),
        crate::store::Revision::of(br#"{ "arti": 2, "name": "App" }"#).to_string()
    );
    assert!(loaded.modified.is_some());
    let none = load_manifest(&ctx(), &open("none")).unwrap();
    assert_eq!((none.manifest.state, none.revision), (State::Absent, None));
    for folder in ["linked", "dir"] {
        let loaded = load_manifest(&ctx(), &open(folder)).unwrap();
        assert_eq!(loaded.manifest.state, State::Ignored, "{folder}");
        assert_eq!(
            loaded.manifest.name, None,
            "{folder}: nothing is read through it"
        );
    }
}

#[test]
fn load_ignores_a_manifest_above_its_cap_without_reading_it_all() {
    let s = Scratch::new();
    s.bytes(
        "root/big/arti.json",
        &vec![b' '; as_usize::MANIFEST_MAX_BYTES + 1],
    );
    let root = s.root();
    let dir = root.open_dir(&ctx(), &rel("big")).unwrap();
    let loaded = load_manifest(&ctx(), &dir).unwrap();
    assert_eq!(issues(&loaded.manifest), [(code::TOO_LARGE, None)]);
}

#[test]
fn a_folder_with_its_entry_is_an_app_and_a_v1_manifest_keeps_it_a_folder() {
    let s = Scratch::new();
    s.file("root/plain/app.html", "<p>");
    s.file(
        "root/named/arti.json",
        r#"{ "arti": 2, "entry": "dist/index.html" }"#,
    );
    s.file("root/named/dist/index.html", "<p>");
    s.file("root/named/app.html", "<p>");
    s.file(
        "root/missing/arti.json",
        r#"{ "arti": 2, "entry": "dist/index.html" }"#,
    );
    s.file("root/missing/app.html", "<p>");
    s.file("root/broken/arti.json", "{ not json");
    s.file("root/broken/app.html", "<p>");
    s.dir("root/folder-entry/app.html");
    s.dir("root/empty");
    let root = s.root();
    let entry = |r: &str| {
        folder(&ctx(), &root, &rel(r))
            .unwrap()
            .entry
            .map(|e| e.to_string())
    };
    assert_eq!(entry("plain").as_deref(), Some("app.html"));
    assert_eq!(entry("named").as_deref(), Some("dist/index.html"));
    assert_eq!(entry("missing"), None, "a named entry replaces app.html");
    assert_eq!(
        entry("broken").as_deref(),
        Some("app.html"),
        "ignored, still an app"
    );
    assert_eq!(entry("folder-entry"), None);
    assert_eq!(entry("empty"), None);
}

#[test]
fn the_owners_of_a_data_file_are_the_apps_whose_data_holds_it() {
    let s = Scratch::new();
    s.file("root/apps/outer/app.html", "<p>");
    s.file("root/apps/outer/data/inner/app.html", "<p>");
    s.dir("root/apps/outer/data/inner/data");
    s.file("root/apps/plain/data/x.json", "{}");
    let root = s.root();
    let owners = |r: &str| -> Vec<(String, String)> {
        data_owners(&ctx(), &root, &rel(r))
            .unwrap()
            .into_iter()
            .map(|o| (o.app.to_string(), o.below.to_string()))
            .collect()
    };
    assert_eq!(
        owners("apps/outer/data/inner/data/a.json"),
        [
            ("apps/outer".to_owned(), "inner/data/a.json".to_owned()),
            ("apps/outer/data/inner".to_owned(), "a.json".to_owned())
        ]
    );
    assert_eq!(
        owners("apps/outer/Data/b.json"),
        [("apps/outer".to_owned(), "b.json".to_owned())],
        "in any spelling"
    );
    assert_eq!(
        owners("apps/outer/data"),
        [],
        "the folder itself is not in it"
    );
    assert_eq!(owners("apps/plain/data/x.json"), [], "not an app");
    assert_eq!(owners("apps/outer/app.html"), []);
    assert_eq!(owners("apps/nowhere/data/x.json"), []);
}
