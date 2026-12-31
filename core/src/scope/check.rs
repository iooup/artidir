//! What every pattern guarantees, checked by the fuzz target in
//! `core/fuzz/` and by the property tests. Compiled for tests and fuzzing
//! only.

use super::{Pattern, fold};
use crate::refs::Rel;

/// Splits `text` at its first newline into a pattern and a rel, and checks
/// that parsing and matching never panic, that what matches exactly also
/// matches in any spelling, that folding is idempotent, and that a valid
/// rel is matched by its own literal pattern in every spelling.
pub(crate) fn pattern_and_rel(text: &str) {
    let (pattern, rel) = text.split_once('\n').unwrap_or((text, ""));
    assert_eq!(fold(&fold(rel)), fold(rel), "folding is idempotent");
    if let Ok(parsed) = Pattern::parse(pattern) {
        assert_eq!(parsed.as_str(), pattern);
        if parsed.matches(rel) {
            assert!(parsed.matches_any_spelling(rel));
        }
    }
    if let Ok(valid) = Rel::parse(rel)
        && !valid.is_root()
    {
        let literal = Pattern::literal(rel);
        assert!(literal.is_ok(), "a valid rel is a literal pattern: {rel:?}");
        if let Ok(literal) = literal {
            assert!(literal.matches(rel));
            assert!(literal.matches_any_spelling(rel));
            assert!(literal.matches_any_spelling(&fold(rel)));
        }
    }
}
