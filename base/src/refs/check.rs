//! What every successful parse guarantees, checked by the fuzz target in
//! `core/fuzz/` and by the property tests. Compiled for tests and fuzzing
//! only.

use super::{Ref, Rel};
use crate::limits::{REL_MAX_BYTES, SEGMENT_MAX_BYTES};

/// Parses any text as a Ref; when it parses, checks that it is its own
/// canonical text, that its rel obeys `spec/format.md` §5, and that
/// rebuilding it segment by segment gives the same Ref.
pub fn any_text(text: &str) {
    let Ok(parsed) = Ref::parse(text) else {
        return;
    };
    assert_eq!(parsed.to_string(), text);
    let rel = parsed.rel();
    assert_eq!(
        Rel::parse(rel.as_str()).as_ref(),
        Ok(rel),
        "a Ref's rel parses alone"
    );
    assert!(rel.as_str().len() as u64 <= REL_MAX_BYTES);
    for segment in rel.segments() {
        assert!(!segment.is_empty());
        assert!(!segment.starts_with('.'));
        assert!(segment.len() as u64 <= SEGMENT_MAX_BYTES);
        assert!(!segment.contains(['/', '\\']));
        assert!(!segment.chars().any(|c| c < '\u{20}'));
    }
    let rebuilt = rel
        .segments()
        .try_fold(Rel::root(), |acc, segment| acc.join(segment));
    assert_eq!(
        rebuilt.as_ref(),
        Ok(rel),
        "joining the segments rebuilds it"
    );
    if let Some(parent) = rel.parent() {
        assert!(rel.is_within(&parent));
        assert!(!parent.is_within(rel));
        assert_eq!(
            parent.join(rel.name().unwrap_or_default()).as_ref(),
            Ok(rel)
        );
    }
    assert!(rel.is_within(&Rel::root()));
    let again = Ref::new(parsed.source().clone(), rel.clone());
    assert_eq!(again.cmp(&parsed), std::cmp::Ordering::Equal);
}
