//! `core/search`: folding, the index, and the bounded content scan.

use super::{Caller, Index, Match, fold, search};
use crate::catalog::{ArtifactKind, Item};
use crate::ctx::Ctx;
use crate::fsroot::Bounds;
use crate::refs::{Ref, Rel, SourceId};
use crate::testing::{Scratch, ctx};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

#[test]
fn folding_joins_case_marks_and_arabic_letter_forms() {
    assert_eq!(fold("CAFÉ"), "cafe");
    assert_eq!(fold("Straße"), "strasse");
    assert_eq!(fold("أحمد"), fold("احمد"));
    assert_eq!(fold("إسلام"), fold("اسلام"));
    assert_eq!(fold("آمنة"), fold("امنه"));
    assert_eq!(fold("مكتبة"), fold("مكتبه"));
    assert_eq!(fold("على"), fold("علي"));
    assert_eq!(fold("فارسی"), fold("فارسي"));
    assert_eq!(fold("ٱلله"), fold("الله"));
    assert_eq!(fold("مـــحمد"), fold("محمد"), "tatweel");
    assert_eq!(fold("مُحَمَّد"), fold("محمد"), "harakat");
    assert_ne!(fold("كتب"), fold("كتاب"));
    assert_eq!(
        fold("Id: Müller e\u{0301}É – كِتابٌ, X"),
        "id: muller ee – كتاب, x",
        "letters and marks among ASCII"
    );
}

fn everyone() -> (impl Fn(&Item) -> bool, impl Fn(&Ref) -> bool) {
    (|_: &Item| true, |_: &Ref| true)
}

fn find(s: &Scratch, query: &str, content: bool) -> Vec<(String, Match, Option<u64>)> {
    let root = Arc::new(s.root());
    let (list, read) = everyone();
    let caller = Caller {
        may_list: &list,
        may_read: &read,
    };
    let (hits, _) = search(
        &ctx(),
        &Index::default(),
        &[root],
        query,
        50,
        content,
        &caller,
    )
    .unwrap();
    hits.into_iter()
        .map(|h| (h.item.target.to_string(), h.matched, h.line))
        .collect()
}

#[test]
fn names_manifest_text_and_tags_match_folded() {
    let s = Scratch::new();
    s.file("root/notes/Café Notes.md", "x");
    s.file(
        "root/apps/tasks/arti.json",
        r#"{ "arti": 2, "name": "Board", "desc": "مهام اليوم", "tags": ["daily"] }"#,
    );
    s.file("root/apps/tasks/app.html", "<p>");
    s.file("root/.hidden/cafe.md", "hidden");
    let names = |q: &str| -> Vec<String> { find(&s, q, false).into_iter().map(|h| h.0).collect() };
    assert_eq!(names("cafe"), ["main:notes/Café Notes.md"]);
    assert_eq!(names("board"), ["main:apps/tasks"], "the manifest's name");
    assert_eq!(names("مهام"), ["main:apps/tasks"]);
    assert_eq!(names("DAILY"), ["main:apps/tasks"]);
    assert!(names("nothing").is_empty());
    assert!(names("").is_empty());
    assert!(names("hidden").is_empty());
}

#[test]
fn a_better_name_match_ranks_first() {
    let s = Scratch::new();
    s.file("root/a/plan.md", "x");
    s.file("root/b/my plan.md", "x");
    s.file("root/c/plan.md.bak", "x");
    s.dir("root/plan.md");
    let order: Vec<String> = find(&s, "plan.md", false)
        .into_iter()
        .map(|h| h.0)
        .collect();
    assert_eq!(
        order,
        [
            "main:a/plan.md",
            "main:plan.md",
            "main:c/plan.md.bak",
            "main:b/my plan.md"
        ]
    );
}

#[test]
fn contents_match_with_their_line_and_a_bounded_snippet() {
    let s = Scratch::new();
    s.file("root/notes/people.md", "# أحمد\n\nمكتبة المدينة\n");
    s.file("root/notes/coffee.md", "Notes from the Café\n");
    s.file("root/notes/long.txt", &format!("{}ÉTÉ\n", "é".repeat(200)));
    s.file("root/notes/pic.png", "Café");
    let hits = find(&s, "احمد", true);
    assert_eq!(
        hits,
        [("main:notes/people.md".to_owned(), Match::Content, Some(1))]
    );
    assert_eq!(find(&s, "مكتبه", true)[0].2, Some(3));
    assert_eq!(
        find(&s, "CAFE", true),
        [("main:notes/coffee.md".to_owned(), Match::Content, Some(1))],
        "not the image"
    );
    assert!(
        find(&s, "cafe", false).is_empty(),
        "content only when asked"
    );
    let root = Arc::new(s.root());
    let (list, read) = everyone();
    let caller = Caller {
        may_list: &list,
        may_read: &read,
    };
    let (hits, _) = search(&ctx(), &Index::default(), &[root], "ete", 50, true, &caller).unwrap();
    let snippet = hits[0].snippet.as_deref().unwrap();
    assert!(
        snippet.len() <= 160 && snippet.starts_with('é'),
        "{snippet}"
    );
}

/// Several threads read the files: a search that stops at its limit gives
/// the newest files that match all the same, and says that it stopped.
#[test]
fn a_content_search_gives_the_newest_matches_and_says_when_it_stopped() {
    let s = Scratch::new();
    for n in 0..60_u64 {
        let rel = format!("root/n{n:02}.md");
        s.file(&rel, if n % 2 == 0 { "needle" } else { "hay" });
        let file = std::fs::File::options()
            .write(true)
            .open(s.path.join(&rel))
            .unwrap();
        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000 + n))
            .unwrap();
    }
    let root = Arc::new(s.root());
    let (list, read) = everyone();
    let caller = Caller {
        may_list: &list,
        may_read: &read,
    };
    let index = Index::default();
    let found = |limit| {
        let roots = [Arc::clone(&root)];
        let (hits, stopped) =
            search(&ctx(), &index, &roots, "needle", limit, true, &caller).unwrap();
        let names: Vec<String> = hits.into_iter().map(|h| h.item.name).collect();
        (names, stopped)
    };
    for _ in 0..20 {
        assert_eq!(
            found(3),
            (
                vec!["n54.md".into(), "n56.md".into(), "n58.md".into()],
                true
            )
        );
    }
    let (all, stopped) = found(30);
    assert_eq!(
        (all.len(), stopped),
        (30, false),
        "the last match is the last file"
    );
}

#[test]
fn the_caller_sees_only_what_it_may_list_and_contents_it_may_read() {
    let s = Scratch::new();
    s.file("root/open/plan.md", "secret plan");
    s.file("root/closed/plan.md", "secret plan");
    let root = Arc::new(s.root());
    let list = |item: &Item| item.target.rel().as_str().starts_with("open");
    let read = |r: &Ref| r.rel().as_str().starts_with("nowhere");
    let caller = Caller {
        may_list: &list,
        may_read: &read,
    };
    let (hits, _) = search(
        &ctx(),
        &Index::default(),
        &[Arc::clone(&root)],
        "plan",
        50,
        true,
        &caller,
    )
    .unwrap();
    let refs: Vec<String> = hits.iter().map(|h| h.item.target.to_string()).collect();
    assert_eq!(refs, ["main:open/plan.md"]);
    let (hits, _) = search(
        &ctx(),
        &Index::default(),
        &[root],
        "secret",
        50,
        true,
        &caller,
    )
    .unwrap();
    assert!(hits.is_empty(), "no content without read");
}

#[test]
fn the_index_is_rebuilt_when_invalidated() {
    let s = Scratch::new();
    s.file("root/a.md", "x");
    let root = Arc::new(s.root());
    let index = Index::default();
    let (list, read) = everyone();
    let caller = Caller {
        may_list: &list,
        may_read: &read,
    };
    let names = |index: &Index| -> Vec<String> {
        let (hits, _) = search(
            &ctx(),
            index,
            &[Arc::clone(&root)],
            "b.md",
            50,
            false,
            &caller,
        )
        .unwrap();
        hits.into_iter()
            .map(|h| h.item.target.to_string())
            .collect()
    };
    assert!(names(&index).is_empty());
    s.file("root/b.md", "x");
    assert!(
        names(&index).is_empty(),
        "the snapshot stands until it ages or is invalidated"
    );
    index.invalidate(root.source());
    assert_eq!(names(&index), ["main:b.md"]);
}

/// Told which paths changed, the index says what a scan of the whole source
/// would, and looks at the folders of those paths alone.
#[test]
fn a_change_is_looked_at_in_its_own_folder_alone() {
    let s = Scratch::new();
    s.file("root/apps/a/app.html", "<p>");
    s.file("root/apps/a/data/days/1.json", "{}");
    s.file("root/apps/b/data/2.json", "{}");
    s.file("root/notes/deep/n.md", "x");
    let root = Arc::new(s.root());
    let index = Index::default();
    let seen = |index: &Index| -> Vec<String> {
        let snapshot = index.snapshot(&ctx(), &root).unwrap();
        let mut seen: Vec<String> = snapshot
            .items
            .iter()
            .map(|i| format!("{:?} {:?}", i.item, i.text))
            .collect();
        seen.sort();
        seen
    };
    seen(&index);
    let told = |rels: &[&str]| {
        let rels: Vec<Rel> = rels.iter().map(|r| Rel::parse(r).unwrap()).collect();
        index.changed(root.source(), &rels);
    };
    let path = |rel: &str| s.path.join("root").join(rel);
    let same = |why: &str| assert_eq!(seen(&index), seen(&Index::default()), "{why}");

    s.file("root/apps/a/data/days/1.json", "{\"n\": 1}");
    s.file("root/apps/a/data/days/3.json", "{}");
    told(&["apps/a/data/days/1.json", "apps/a/data/days/3.json"]);
    same("a file written, and one made");
    s.file("root/apps/b/arti.json", r#"{ "arti": 2, "name": "Beta" }"#);
    s.file("root/apps/b/app.html", "<p>");
    told(&["apps/b/arti.json", "apps/b/app.html"]);
    same("a folder that became an app, with a name");
    std::fs::remove_file(path("apps/a/app.html")).unwrap();
    told(&["apps/a/app.html"]);
    same("an app that is one no more");
    s.file("root/notes/new/below/m.md", "x");
    told(&["notes/new/below/m.md"]);
    same("a file told before the folders made for it");
    s.file("root/notes/made/in/m.md", "x");
    told(&["notes/made", "notes/made/in", "notes/made/in/m.md"]);
    same("folders made, each told with what it holds");
    std::fs::rename(path("notes/deep"), path("notes/moved")).unwrap();
    told(&["notes/deep", "notes/moved"]);
    same("a folder renamed with what it holds");
    std::fs::remove_dir_all(path("notes/new")).unwrap();
    told(&["notes/new/below/m.md"]);
    same("a file gone with the folders above it");
    s.file("root/top.md", "x");
    told(&["top.md"]);
    same("a file at the top");

    // What was told of is all that is looked at.
    s.file("root/apps/b/data/untold.json", "{}");
    told(&["notes/moved/n.md"]);
    assert!(!seen(&index).iter().any(|i| i.contains("untold")));
    told(&["apps/b/data/untold.json"]);
    same("told of it");

    // A link shows what changed elsewhere, so the whole source is scanned.
    s.symlink("root/links/to.json", "../apps/b/data/2.json");
    told(&["links/to.json"]);
    same("a link made");
    s.file("root/apps/b/data/2.json", "{\"longer\": true}");
    told(&["apps/b/data/2.json"]);
    same("what a link reaches changed");
}

/// A source moved to another folder keeps its id: what was found in the
/// folder it left never answers for the one it has now, though the request
/// that found it ended after the move.
#[test]
fn a_snapshot_answers_for_its_own_folder_alone() {
    let (left, now) = (Scratch::new(), Scratch::new());
    left.file("root/old.md", "x");
    now.file("root/new.md", "x");
    let index = Index::default();
    let (list, read) = everyone();
    let caller = Caller {
        may_list: &list,
        may_read: &read,
    };
    let names = |s: &Scratch| -> Vec<String> {
        let roots = [Arc::new(s.root())];
        let (hits, _) = search(&ctx(), &index, &roots, ".md", 50, false, &caller).unwrap();
        hits.into_iter()
            .map(|h| h.item.target.to_string())
            .collect()
    };
    assert_eq!(names(&left), ["main:old.md"]);
    assert_eq!(names(&now), ["main:new.md"]);
}

/// A write and the watch say what changed while a scan is under way: they
/// wait for no scan, and what it found is not kept as it is, since it may
/// have read a folder before the change: the folder is looked at again, or
/// the source where the change may be anywhere.
#[test]
fn a_change_during_a_scan_does_not_wait_for_it_and_ends_what_it_found() {
    crossed(|index, source| index.changed(source, &[Rel::parse("notes/b.md").unwrap()]));
    crossed(Index::invalidate);
}

fn crossed(tell: fn(&Index, &SourceId)) {
    let s = Scratch::new();
    s.file("root/notes/a.md", "x");
    let root = Arc::new(s.root());
    let index = Arc::new(Index::default());
    let (list, read) = everyone();
    let caller = Caller {
        may_list: &list,
        may_read: &read,
    };
    let find = |ctx: &Ctx, query: &str| {
        search(ctx, &index, &[Arc::clone(&root)], query, 50, false, &caller)
            .unwrap()
            .0
            .len()
    };
    // Asked at each step of the scan: at the first, a change is told from
    // another thread, as the watch tells one.
    let told = Arc::new(OnceLock::new());
    let during = {
        let (index, told) = (Arc::clone(&index), Arc::clone(&told));
        let source = root.source().clone();
        Ctx::background().standing(move || {
            told.get_or_init(|| {
                let (done, waited) = mpsc::channel();
                let (index, source) = (Arc::clone(&index), source.clone());
                std::thread::spawn(move || {
                    tell(&index, &source);
                    let _ = done.send(());
                });
                waited.recv_timeout(Duration::from_secs(5)).is_ok()
            });
            true
        })
    };
    assert_eq!(find(&during, "a.md"), 1);
    assert_eq!(told.get(), Some(&true), "the change waited for the scan");
    s.file("root/notes/b.md", "x");
    assert_eq!(find(&ctx(), "b.md"), 1, "the scan's snapshot was kept");
}

#[test]
fn a_scan_never_follows_a_symlink_into_a_loop() {
    let s = Scratch::new();
    s.file("root/a/x.md", "x");
    s.symlink("root/a/loop", "..");
    let root = s.root();
    let scan = crate::catalog::scan(
        &ctx(),
        &root,
        Bounds {
            entries: 1000,
            depth: 32,
        },
    )
    .unwrap();
    let mut refs: Vec<(String, ArtifactKind)> = scan
        .items
        .iter()
        .map(|i| (i.target.to_string(), i.kind))
        .collect();
    refs.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        refs,
        [
            ("main:a".to_owned(), ArtifactKind::Folder),
            ("main:a/loop".to_owned(), ArtifactKind::Folder),
            ("main:a/x.md".to_owned(), ArtifactKind::File),
        ]
    );
    assert!(!scan.truncated);
    let capped = crate::catalog::scan(
        &ctx(),
        &root,
        Bounds {
            entries: 2,
            depth: 32,
        },
    )
    .unwrap();
    assert_eq!((capped.items.len(), capped.truncated), (2, true));
    let shallow = crate::catalog::scan(
        &ctx(),
        &root,
        Bounds {
            entries: 1000,
            depth: 1,
        },
    )
    .unwrap();
    assert_eq!((shallow.items.len(), shallow.truncated), (1, true));
}

#[test]
fn a_link_is_read_only_when_its_own_ref_is_readable_too() {
    let s = Scratch::new();
    s.file("root/open/plan.md", "secret plan");
    s.symlink("root/closed/link.md", "../open/plan.md");
    let root = Arc::new(s.root());
    let list = |_: &Item| true;
    let read = |r: &Ref| r.rel().as_str().starts_with("open");
    let caller = Caller {
        may_list: &list,
        may_read: &read,
    };
    let (hits, _) = search(
        &ctx(),
        &Index::default(),
        &[root],
        "secret",
        50,
        true,
        &caller,
    )
    .unwrap();
    let refs: Vec<String> = hits.iter().map(|h| h.item.target.to_string()).collect();
    assert_eq!(refs, ["main:open/plan.md"]);
}
