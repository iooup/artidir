//! Table tests for every rule of `spec/format.md` §5 (portable relative
//! paths) and `spec/refs-and-storage.md` §1–2 (source ids and Refs).

use super::{OwnRoot, Ref, RefError, Rel, SourceId, percent_decode, percent_encode};
use crate::limits::{REL_MAX_BYTES, SEGMENT_MAX_BYTES};
use std::collections::HashSet;

/// A rel of exactly `len` bytes: segments of nine `a`s joined by `/`.
fn rel_of_len(len: usize) -> String {
    (0..len)
        .map(|i| if i % 10 == 9 { '/' } else { 'a' })
        .collect()
}

fn max(limit: u64) -> usize {
    usize::try_from(limit).unwrap()
}

#[test]
fn source_ids_follow_the_grammar() {
    let longest = format!("a{}", "-".repeat(31));
    for id in [
        "main", "a", "0", "a-b", "a--b", "a-", "0-", "docs2", &longest,
    ] {
        let parsed = SourceId::parse(id).unwrap_or_else(|e| panic!("{id:?}: {e}"));
        assert_eq!(parsed.as_str(), id);
        assert_eq!(parsed.to_string(), id);
    }
    let too_long = format!("a{}", "b".repeat(32));
    for id in [
        "", "-a", "A", "Main", "a_b", "a.b", "a b", "a:b", "a/b", "é", "٠", &too_long,
    ] {
        assert_eq!(SourceId::parse(id), Err(RefError::SourceId), "{id:?}");
    }
}

#[test]
fn the_roots_the_core_opens_itself_have_ids_a_source_could_have() {
    for root in OwnRoot::ALL {
        let id = SourceId::own(root);
        assert_eq!(SourceId::parse(root.id()), Ok(id.clone()), "{root:?}");
        assert!(!id.is_main(), "{root:?}");
    }
}

#[test]
fn main_is_the_workspace_source() {
    assert_eq!(SourceId::main(), SourceId::parse("main").unwrap());
    assert!(SourceId::main().is_main());
    assert!(!SourceId::parse("mainly").unwrap().is_main());
}

#[test]
fn valid_rels_are_kept_byte_for_byte() {
    let long_segment = "s".repeat(max(SEGMENT_MAX_BYTES));
    // 127 two-byte letters: 254 bytes, within the segment cap.
    let arabic_segment = "م".repeat(127);
    let longest = rel_of_len(max(REL_MAX_BYTES));
    for rel in [
        ".",
        "a",
        "a/b",
        "notes/2026-09-28.md",
        "apps/tasks/data/board.json",
        "a b/c d.md",
        " a /b ",
        "ملاحظات/يوم.md",
        "caf\u{e9}.md",
        "cafe\u{301}.md",
        "A.md",
        "a:b",
        "C:/x",
        "a..b",
        "a./b.",
        "a...",
        "~/x",
        "*?[]{}",
        // Only C0 controls are refused: DEL and C1 controls are not C0.
        "a\u{7f}b",
        "a\u{85}b",
        &long_segment,
        &arabic_segment,
        &longest,
    ] {
        let parsed = Rel::parse(rel).unwrap_or_else(|e| panic!("{rel:?}: {e}"));
        assert_eq!(parsed.as_str(), rel);
        assert_eq!(parsed.to_string(), rel);
    }
}

#[test]
fn invalid_rels_name_the_rule_they_break() {
    let long_segment = "s".repeat(max(SEGMENT_MAX_BYTES) + 1);
    // 128 two-byte letters: 128 characters but 256 bytes.
    let arabic_segment = "م".repeat(128);
    let too_long = rel_of_len(max(REL_MAX_BYTES) + 1);
    let cases: &[(&str, RefError)] = &[
        ("", RefError::Empty),
        ("/", RefError::Absolute),
        ("/a", RefError::Absolute),
        ("/etc/passwd", RefError::Absolute),
        ("a/", RefError::TrailingSlash),
        ("a/b/", RefError::TrailingSlash),
        ("a//b", RefError::EmptySegment),
        ("./a", RefError::DotSegment),
        ("a/./b", RefError::DotSegment),
        ("a/.", RefError::DotSegment),
        ("..", RefError::DotSegment),
        ("../outside.md", RefError::DotSegment),
        ("a/../b", RefError::DotSegment),
        ("a/..", RefError::DotSegment),
        (".hidden", RefError::Hidden),
        (".artidir/preferences.json", RefError::Hidden),
        ("a/.git/config", RefError::Hidden),
        ("a/.DS_Store", RefError::Hidden),
        ("...", RefError::Hidden),
        ("a\\b", RefError::Backslash),
        ("\\a", RefError::Backslash),
        ("C:\\x", RefError::Backslash),
        ("..\\outside.md", RefError::Backslash),
        ("a\0b", RefError::Control),
        ("\0", RefError::Control),
        ("a\nb", RefError::Control),
        ("a\rb", RefError::Control),
        ("\tx", RefError::Control),
        ("a\u{1b}b", RefError::Control),
        ("a\u{1f}", RefError::Control),
        (&long_segment, RefError::SegmentTooLong),
        (&arabic_segment, RefError::SegmentTooLong),
        (&too_long, RefError::TooLong),
    ];
    for (rel, error) in cases {
        assert_eq!(Rel::parse(rel), Err(*error), "{rel:?}");
    }
}

#[test]
fn every_ref_error_has_a_message() {
    for error in RefError::ALL {
        let message = error.to_string();
        assert!(!message.is_empty(), "{error:?} has a message");
    }
}

#[test]
fn refs_parse_to_a_source_and_a_rel_and_format_back_exactly() {
    for (text, source, rel) in [
        ("main:.", "main", "."),
        ("main:a.md", "main", "a.md"),
        ("main:apps/tasks/app.html", "main", "apps/tasks/app.html"),
        ("docs-2:notes/x.md", "docs-2", "notes/x.md"),
        ("main:a:b", "main", "a:b"),
        ("main:ملاحظات/يوم.md", "main", "ملاحظات/يوم.md"),
    ] {
        let parsed = Ref::parse(text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
        assert_eq!(parsed.source().as_str(), source);
        assert_eq!(parsed.rel().as_str(), rel);
        assert_eq!(parsed.to_string(), text);
        let built = Ref::new(SourceId::parse(source).unwrap(), Rel::parse(rel).unwrap());
        assert_eq!(built, parsed);
    }
}

#[test]
fn invalid_refs_are_refused() {
    let cases: &[(&str, RefError)] = &[
        ("", RefError::MissingSource),
        ("main", RefError::MissingSource),
        ("/var/notes.md", RefError::MissingSource),
        ("main:", RefError::Empty),
        (":a.md", RefError::SourceId),
        ("Main:a.md", RefError::SourceId),
        ("my source:a.md", RefError::SourceId),
        ("C:\\notes\\a.md", RefError::SourceId),
        // Case A-002: a Ref that climbs out of its source.
        ("main:../outside.md", RefError::DotSegment),
        ("main:a/../../outside.md", RefError::DotSegment),
        ("main:/etc/passwd", RefError::Absolute),
        ("file:///etc/passwd", RefError::Absolute),
        ("main:a\\b", RefError::Backslash),
        ("main:a\0b", RefError::Control),
        ("main:a//b", RefError::EmptySegment),
        ("main:a/", RefError::TrailingSlash),
        ("main:./a", RefError::DotSegment),
        ("main:.hidden", RefError::Hidden),
    ];
    for (text, error) in cases {
        assert_eq!(Ref::parse(text), Err(*error), "{text:?}");
    }
}

#[test]
fn unknown_source_ids_are_refused() {
    let known = |id: &SourceId| id.is_main() || id.as_str() == "docs";
    assert!(Ref::parse_known("main:a.md", known).is_ok());
    assert!(Ref::parse_known("docs:a.md", known).is_ok());
    assert_eq!(
        Ref::parse_known("other:a.md", known),
        Err(RefError::UnknownSource)
    );
    // The grammar is checked before the source table.
    assert_eq!(
        Ref::parse_known("Other:a.md", known),
        Err(RefError::SourceId)
    );
    assert_eq!(
        Ref::parse_known("main:../a.md", known),
        Err(RefError::DotSegment)
    );
}

#[test]
fn a_ref_joins_a_name_or_a_rel_inside_it_as_its_rel_does() {
    let app = Ref::parse("docs:apps/tasks").unwrap();
    assert_eq!(
        app.join("data").unwrap(),
        Ref::parse("docs:apps/tasks/data").unwrap()
    );
    assert_eq!(app.join("a/b"), Err(RefError::NotOneSegment));
    let rel = Rel::parse("schemas/board.json").unwrap();
    assert_eq!(
        app.join_rel(&rel).unwrap(),
        Ref::parse("docs:apps/tasks/schemas/board.json").unwrap()
    );
    let root = Ref::parse("docs:.").unwrap();
    assert_eq!(root.join("x").unwrap(), Ref::parse("docs:x").unwrap());
    assert_eq!(root.join_rel(&Rel::root()).unwrap(), root);
    let long = Ref::parse(&format!("docs:{}", rel_of_len(max(REL_MAX_BYTES)))).unwrap();
    assert_eq!(long.join("x"), Err(RefError::TooLong));
}

#[test]
fn refs_compare_byte_for_byte_without_folding() {
    let a = |text: &str| Ref::parse(text).unwrap();
    assert_eq!(a("main:a.md"), a("main:a.md"));
    assert_ne!(a("main:A.md"), a("main:a.md"));
    // Precomposed and decomposed é are different Refs.
    assert_ne!(a("main:caf\u{e9}.md"), a("main:cafe\u{301}.md"));
    assert_ne!(a("main:a.md"), a("docs:a.md"));
    let set: HashSet<Ref> = ["main:a.md", "main:a.md", "main:A.md"]
        .into_iter()
        .map(a)
        .collect();
    assert_eq!(set.len(), 2);
}

#[test]
fn refs_sort_as_their_text_sorts() {
    // `:` sorts after `-` and digits and before letters, so ordering by
    // (source, rel) would put `a:x` before `a-b:x`; the text puts it after.
    let texts = [
        "a:x", "a-b:x", "a0:x", "ab:x", "main:a", "main:a/b", "main:a-b", "main:a.b", "main:.",
        "main:B", "main:é", "main:z",
    ];
    let mut by_ref: Vec<Ref> = texts.iter().map(|t| Ref::parse(t).unwrap()).collect();
    by_ref.sort();
    let mut by_text = texts.to_vec();
    by_text.sort_unstable();
    let sorted: Vec<String> = by_ref.iter().map(Ref::to_string).collect();
    assert_eq!(sorted, by_text);
}

#[test]
fn the_root_has_no_segments_name_or_parent() {
    let root = Rel::root();
    assert!(root.is_root());
    assert_eq!(root, Rel::parse(".").unwrap());
    assert_eq!(root.as_str(), ".");
    assert_eq!(root.segments().count(), 0);
    assert_eq!(root.name(), None);
    assert_eq!(root.parent(), None);
    assert!(!Rel::parse("a").unwrap().is_root());
}

#[test]
fn rels_split_into_segments_a_name_and_a_parent() {
    let rel = Rel::parse("apps/tasks/app.html").unwrap();
    assert_eq!(
        rel.segments().collect::<Vec<_>>(),
        ["apps", "tasks", "app.html"]
    );
    assert_eq!(rel.name(), Some("app.html"));
    let parent = rel.parent().unwrap();
    assert_eq!(parent.as_str(), "apps/tasks");
    assert_eq!(parent.parent().unwrap().as_str(), "apps");
    assert_eq!(parent.parent().unwrap().parent(), Some(Rel::root()));
}

#[test]
fn joining_a_name_follows_the_same_rules() {
    let root = Rel::root();
    let apps = root.join("apps").unwrap();
    assert_eq!(apps.as_str(), "apps");
    assert_eq!(apps.join("tasks").unwrap().as_str(), "apps/tasks");
    assert_eq!(apps.join("ملاحظات.md").unwrap().as_str(), "apps/ملاحظات.md");
    let cases: &[(&str, RefError)] = &[
        ("", RefError::Empty),
        (".", RefError::DotSegment),
        ("..", RefError::DotSegment),
        (".git", RefError::Hidden),
        ("a/b", RefError::NotOneSegment),
        ("/", RefError::NotOneSegment),
        ("a\\b", RefError::Backslash),
        ("a\nb", RefError::Control),
    ];
    for (name, error) in cases {
        assert_eq!(apps.join(name), Err(*error), "{name:?}");
    }
    let long_name = "n".repeat(max(SEGMENT_MAX_BYTES) + 1);
    assert_eq!(apps.join(&long_name), Err(RefError::SegmentTooLong));
    // A join that makes the rel longer than the cap is refused.
    let near_cap = Rel::parse(&rel_of_len(max(REL_MAX_BYTES) - 1)).unwrap();
    assert_eq!(near_cap.join("b"), Err(RefError::TooLong));
    let fits = Rel::parse(&rel_of_len(max(REL_MAX_BYTES) - 2)).unwrap();
    assert_eq!(fits.join("b").unwrap().as_str().len(), max(REL_MAX_BYTES));
}

#[test]
fn within_means_equal_or_below_on_segment_boundaries() {
    let rel = |text: &str| Rel::parse(text).unwrap();
    assert!(rel("a").is_within(&rel("a")));
    assert!(rel("a/b").is_within(&rel("a")));
    assert!(rel("a/b/c").is_within(&rel("a")));
    assert!(rel("a/b/c").is_within(&rel("a/b")));
    assert!(rel("a").is_within(&Rel::root()));
    assert!(Rel::root().is_within(&Rel::root()));
    assert!(!rel("ab").is_within(&rel("a")));
    assert!(!rel("a.md").is_within(&rel("a")));
    assert!(!rel("a").is_within(&rel("a/b")));
    assert!(!Rel::root().is_within(&rel("a")));
    // Exact bytes: no folding when deciding what a root covers.
    assert!(!rel("A/b").is_within(&rel("a")));
    assert!(!rel("cafe\u{301}/x").is_within(&rel("caf\u{e9}")));
}

#[test]
fn a_valid_rel_is_a_valid_ref_in_any_source() {
    for rel in ["a", "a/b", ".", "../x", "a//b", ".h", "a\\b"] {
        let as_rel = Rel::parse(rel).map(|r| r.to_string());
        let as_ref = Ref::parse(&format!("main:{rel}")).map(|r| r.rel().to_string());
        assert_eq!(as_rel, as_ref, "{rel:?}");
    }
}

mod properties {
    //! Properties of Refs (`spec/refs-and-storage.md` §2) over generated
    //! inputs. The same invariants run under the fuzz target
    //! (`super::super::check`).

    use super::super::check;
    use super::{Ref, Rel};
    use proptest::prelude::*;

    /// A segment a Ref can hold: never starting with `.`, with spaces,
    /// dots, colons, and Arabic and accented letters inside.
    fn segment() -> impl Strategy<Value = String> {
        "[a-zA-Z0-9_\\-\u{627}-\u{64a}é][a-zA-Z0-9_. :\\-\u{627}-\u{64a}é]{0,15}"
    }

    fn segments() -> impl Strategy<Value = Vec<String>> {
        prop::collection::vec(segment(), 1..6)
    }

    /// Text made of the pieces that matter to the grammar.
    fn tricky() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            Just("main:"),
            Just("a"),
            Just("B"),
            Just("/"),
            Just("."),
            Just(".."),
            Just("\\"),
            Just(":"),
            Just("\0"),
            Just("\n"),
            Just("é"),
            Just("e\u{301}"),
            Just("م"),
            Just(" "),
            Just("-"),
        ];
        prop::collection::vec(piece, 0..24).prop_map(|pieces| pieces.concat())
    }

    proptest! {
        #[test]
        fn any_text_parses_or_is_refused_and_never_panics(text in any::<String>()) {
            check::any_text(&text);
            check::any_text(&format!("main:{text}"));
        }

        #[test]
        fn tricky_text_keeps_every_invariant(text in tricky()) {
            check::any_text(&text);
        }

        #[test]
        fn valid_segments_make_a_rel_that_round_trips(parts in segments()) {
            let text = parts.join("/");
            let rel = Rel::parse(&text).unwrap();
            prop_assert_eq!(rel.as_str(), text.as_str());
            prop_assert_eq!(rel.segments().collect::<Vec<_>>(), parts.iter().map(String::as_str).collect::<Vec<_>>());
            let built = parts.iter().try_fold(Rel::root(), |acc, part| acc.join(part)).unwrap();
            prop_assert_eq!(&built, &rel);
            let parsed = Ref::parse(&format!("main:{text}")).unwrap();
            prop_assert_eq!(parsed.rel(), &rel);
            // Walking up reaches the root in one step per segment, and the
            // rel is within every folder on the way.
            let mut up = rel.clone();
            for _ in 0..parts.len() {
                up = up.parent().unwrap();
                prop_assert!(rel.is_within(&up));
            }
            prop_assert!(up.is_root());
        }

        #[test]
        fn one_broken_rule_refuses_the_rel(parts in segments(), at in 0usize..6, rule in 0usize..7) {
            let mut parts = parts;
            let at = at % parts.len();
            match rule {
                0 => parts[at] = String::new(),
                1 => parts[at] = "..".into(),
                2 => parts[at] = ".".into(),
                3 => parts[at] = format!(".{}", parts[at]),
                4 => parts[at].push('\\'),
                5 => parts[at].push('\0'),
                _ => parts[at].push('\u{1f}'),
            }
            let broken = parts.join("/");
            let absolute = format!("/{broken}");
            // A lone `.` is the source root, which is valid.
            prop_assert!(Rel::parse(&broken).is_err() || broken == ".");
            prop_assert!(Rel::parse(&absolute).is_err());
        }

        #[test]
        fn refs_order_as_their_text(a in segments(), b in segments(), sa in "[a-z0-9][a-z0-9-]{0,4}", sb in "[a-z0-9][a-z0-9-]{0,4}") {
            let x = Ref::parse(&format!("{sa}:{}", a.join("/"))).unwrap();
            let y = Ref::parse(&format!("{sb}:{}", b.join("/"))).unwrap();
            prop_assert_eq!(x.cmp(&y), x.to_string().cmp(&y.to_string()));
            prop_assert_eq!(x == y, x.to_string() == y.to_string());
        }
    }
}

#[test]
fn a_rel_joins_below_another_and_says_what_lies_below() {
    let app = Rel::parse("apps/tasks").unwrap();
    let entry = Rel::parse("dist/index.html").unwrap();
    assert_eq!(
        app.join_rel(&entry).unwrap(),
        Rel::parse("apps/tasks/dist/index.html").unwrap()
    );
    assert_eq!(Rel::root().join_rel(&entry).unwrap(), entry);
    assert_eq!(app.join_rel(&Rel::root()).unwrap(), app);
    let file = Rel::parse("apps/tasks/data/board.json").unwrap();
    assert_eq!(
        file.below(&app),
        Some(Rel::parse("data/board.json").unwrap())
    );
    assert_eq!(file.below(&Rel::root()), Some(file.clone()));
    assert_eq!(app.below(&app), None, "nothing lies below itself");
    assert_eq!(Rel::parse("apps/tasks2/x").unwrap().below(&app), None);
    let long = Rel::parse(&"a/".repeat(510)[..1019]).unwrap();
    assert!(long.join_rel(&entry).is_err(), "within RelMaxBytes");
}

#[test]
fn a_uri_path_keeps_the_unreserved_characters_and_what_it_is_told() {
    assert_eq!(
        percent_encode("apps/my board/é.md", b"/"),
        "apps/my%20board/%C3%A9.md"
    );
    assert_eq!(percent_encode("main:a?b#c", b":/"), "main:a%3Fb%23c");
    assert_eq!(percent_encode("main:a/b", b""), "main%3Aa%2Fb");
    assert_eq!(percent_encode("a%2F-._~Z9", b"/"), "a%252F-._~Z9");
    assert_eq!(
        percent_encode("é", "é".as_bytes()),
        "%C3%A9",
        "a byte past ASCII is never kept"
    );
    for text in ["apps/my board/é.md", "a%2F?#", ""] {
        assert_eq!(
            percent_decode(&percent_encode(text, b"/")).as_deref(),
            Some(text)
        );
    }
    assert_eq!(percent_decode("%2"), None, "a cut escape");
    assert_eq!(percent_decode("%zz"), None, "not hex");
    assert_eq!(percent_decode("%C3"), None, "not UTF-8");
}
