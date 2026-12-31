//! The pattern grammar of `spec/format.md` §6 and folding for denies
//! (`spec/capabilities.md` §2, decision 15).

use super::{Pattern, PatternError, fold, protected};
use crate::limits::as_usize;

fn pattern(text: &str) -> Pattern {
    Pattern::parse(text).unwrap_or_else(|e| panic!("{text:?}: {e:?}"))
}

#[test]
fn valid_patterns_parse_and_keep_their_text() {
    for text in [
        "*",
        "**",
        "*.json",
        "cards/*.json",
        "**/*.md",
        "a/**/b",
        "a/**",
        "?.md",
        "notes/2026-??-*.md",
        "ملاحظات/*.md",
        "a b/*",
        "a+b(c)[d]$^.md",
        "a/**/**/b",
    ] {
        assert_eq!(pattern(text).as_str(), text);
    }
}

#[test]
fn invalid_patterns_are_refused() {
    for text in [
        "", "/a", "a/", "a//b", ".", "../a", "./a", "a/./b", "a/..", ".git/**", "a/.*", "a\\b",
        "a\0b", "a\nb", "{a,b}.md", "a{", "}", "a**", "**b", "a/**b/c", "***",
    ] {
        assert_eq!(
            Pattern::parse(text).err(),
            Some(PatternError::Invalid),
            "{text:?}"
        );
    }
    let too_long = "a".repeat(as_usize::PATTERN_MAX_BYTES + 1);
    assert_eq!(Pattern::parse(&too_long).err(), Some(PatternError::TooLong));
    let longest = format!("{}**", "a/".repeat(as_usize::PATTERN_MAX_BYTES / 2 - 1));
    assert_eq!(longest.len(), as_usize::PATTERN_MAX_BYTES);
    assert!(
        Pattern::parse(&longest).is_ok(),
        "a pattern may be longer than a rel"
    );
}

#[test]
fn patterns_match_whole_rels_segment_by_segment() {
    let cases: &[(&str, &str, bool)] = &[
        ("*.json", "a.json", true),
        ("*.json", "a/b.json", false),
        ("*.json", "a.json/b", false),
        ("*", "a", true),
        ("*", "a/b", false),
        ("**", "a", true),
        ("**", "a/b/c", true),
        ("**/*.json", "a.json", true),
        ("**/*.json", "a/b/c.json", true),
        ("**/*.json", "a/b/c.md", false),
        ("a/**", "a", true),
        ("a/**", "a/b/c", true),
        ("a/**", "ab", false),
        ("a/**", "b/a", false),
        ("a/**/b", "a/b", true),
        ("a/**/b", "a/x/y/b", true),
        ("a/**/b", "a/xb", false),
        ("a/**/**/b", "a/b", true),
        ("a/**/**/b", "a/x/b", true),
        ("?.md", "a.md", true),
        ("?.md", "م.md", true),
        ("?.md", "ab.md", false),
        ("?.md", ".md", false),
        ("notes/2026-??-*.md", "notes/2026-09-28 plan.md", true),
        ("notes/2026-??-*.md", "notes/2026-9-28.md", false),
        ("a+b(c)[d]$^.md", "a+b(c)[d]$^.md", true),
        ("a+b(c)[d]$^.md", "aab(c)[d]$^.md", false),
        ("cards/*.json", "cards/a.json", true),
        ("cards/*.json", "Cards/a.json", false),
    ];
    for (text, rel, expected) in cases {
        assert_eq!(pattern(text).matches(rel), *expected, "{text:?} ~ {rel:?}");
    }
}

#[test]
fn only_a_pattern_of_double_stars_matches_the_place_itself() {
    // The empty rel is the folder a pattern is relative to.
    assert!(pattern("**").matches(""));
    assert!(pattern("**").matches_any_spelling(""));
    for text in ["*", "?", "a", "*/**", "**/*"] {
        assert!(!pattern(text).matches(""), "{text:?}");
        assert!(!pattern(text).matches_any_spelling(""), "{text:?}");
    }
}

#[test]
fn denies_match_every_spelling_a_filesystem_may_treat_as_the_same() {
    let cases: &[(&str, &str)] = &[
        ("private/**", "Private/x.md"),
        ("private/**", "PRIVATE"),
        ("arti.json", "ARTI.JSON"),
        ("arti.json", "Arti.json"),
        // Precomposed é in the pattern, decomposed in the rel, and back.
        ("caf\u{e9}/*", "cafe\u{301}/x"),
        ("cafe\u{301}/*", "CAF\u{c9}/x"),
        // Arabic alef with hamza above, precomposed and decomposed.
        ("\u{623}سرار/**", "\u{627}\u{654}سرار/x"),
        ("stra\u{df}e.md", "STRASSE.md"),
        ("?.md", "e\u{301}.md"),
    ];
    for (text, rel) in cases {
        let p = pattern(text);
        assert!(!p.matches(rel), "exact bytes differ: {text:?} ~ {rel:?}");
        assert!(p.matches_any_spelling(rel), "{text:?} ~ {rel:?}");
    }
    // What matches exactly matches in any spelling too.
    for (text, rel) in [("?.md", "\u{df}.md"), ("a/**", "a/b"), ("*.json", "a.json")] {
        assert!(pattern(text).matches(rel));
        assert!(
            pattern(text).matches_any_spelling(rel),
            "{text:?} ~ {rel:?}"
        );
    }
    assert!(!pattern("private/**").matches_any_spelling("privatex/a"));
}

#[test]
fn a_literal_pattern_has_no_wildcards() {
    let literal = Pattern::literal("a*?.md").unwrap();
    assert!(literal.matches("a*?.md"));
    assert!(!literal.matches("abc.md"));
    assert!(literal.matches_any_spelling("A*?.MD"));
    assert_eq!(
        Pattern::literal("a/../b").err(),
        Some(PatternError::Invalid)
    );
    // Braces are only reserved in the grammar; a file name may hold them.
    let braces = Pattern::literal("app{1}.html").unwrap();
    assert!(braces.matches_any_spelling("APP{1}.html"));
}

/// A folder taken literally, and all below it, in every spelling: how a
/// place a set proposes is left out of a wider grant.
#[test]
fn a_literal_folder_and_below_matches_it_and_what_it_holds() {
    let place = Pattern::literal_and_below("site/b*{1}").unwrap();
    assert_eq!(place.as_str(), "site/b*{1}/**");
    for inside in [
        "site/b*{1}",
        "site/b*{1}/app.html",
        "site/b*{1}/data/x/y.json",
    ] {
        assert!(place.matches(inside), "{inside}");
    }
    assert!(place.matches_any_spelling("SITE/B*{1}/Data/x.json"));
    for outside in ["site/bx{1}", "site/b*{1}x", "site", "site/b*{1}x/y", ""] {
        assert!(!place.matches_any_spelling(outside), "{outside}");
    }
    assert_eq!(
        Pattern::literal_and_below("a/../b").err(),
        Some(PatternError::Invalid)
    );
}

#[test]
fn protected_names_are_literal_folded_patterns() {
    let names = protected(Some("index.html"));
    let texts: Vec<&str> = names.iter().map(Pattern::as_str).collect();
    assert_eq!(texts, ["arti.json", "app.html", "index.html"]);
    assert!(names.iter().any(|p| p.matches_any_spelling("App.HTML")));
    assert!(names.iter().any(|p| p.matches_any_spelling("INDEX.html")));
    assert!(!names.iter().any(|p| p.matches_any_spelling("app.htm")));
    assert_eq!(protected(None).len(), 2);
    assert_eq!(protected(Some("app.html")).len(), 2, "no duplicates");
    assert_eq!(
        protected(Some("app{1}.html")).len(),
        3,
        "an entry is never dropped"
    );
}

#[test]
fn folding_is_case_and_normalization_blind_and_idempotent() {
    let forms = ["\u{c9}COLE", "\u{e9}cole", "e\u{301}cole", "E\u{301}COLE"];
    for form in forms {
        assert_eq!(fold(form), fold(forms[0]), "{form:?}");
        assert_eq!(fold(&fold(form)), fold(form));
    }
    assert_eq!(fold("Stra\u{df}e"), fold("STRASSE"));
    assert_ne!(fold("a"), fold("b"));
}

mod properties {
    use super::super::check;
    use proptest::prelude::*;

    /// Text made of the pieces that matter to patterns and folding.
    fn tricky() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            Just("a"),
            Just("A"),
            Just("*"),
            Just("**"),
            Just("?"),
            Just("/"),
            Just("."),
            Just("{"),
            Just("\n"),
            Just("\u{e9}"),
            Just("e\u{301}"),
            Just("\u{df}"),
            Just("\u{623}"),
            Just("\u{627}\u{654}"),
            Just("\u{130}"),
        ];
        prop::collection::vec(piece, 0..24).prop_map(|pieces| pieces.concat())
    }

    proptest! {
        #[test]
        fn any_pattern_and_rel_keep_every_invariant(text in any::<String>()) {
            check::pattern_and_rel(&text);
        }

        #[test]
        fn tricky_patterns_and_rels_keep_every_invariant(text in tricky()) {
            check::pattern_and_rel(&text);
        }
    }
}
