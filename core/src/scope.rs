//! `core/scope`: the pattern grammar of `spec/format.md` §6, compiled to
//! matchers that run in time linear in the rel's length (`regex`), and the
//! folding that makes denies catch every spelling a filesystem may treat as
//! the same name (`spec/capabilities.md` §2, decision 15). Pure.
//!
//! A pattern is a rel with wildcards: `*` any run of characters within one
//! segment, `?` one character, `**` zero or more whole segments (only as a
//! whole segment). Its literal parts follow the rel rules of
//! `spec/format.md` §5 — no hidden, empty, `.`, or `..` segments, no
//! backslash or control characters — so a pattern can only name what a Ref
//! can. `{` and `}` are reserved. Patterns match rels relative to the folder
//! they apply to; the empty rel is that folder itself.

use crate::limits::PATTERN_MAX_BYTES;
use crate::refs::Rel;
use caseless::Caseless;
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

/// Why a pattern was refused; the manifest issue codes of
/// `spec/format.md` §7 and `spec/limits.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PatternError {
    /// `pattern_too_long`: longer than `PatternMaxBytes`.
    TooLong,
    /// `pattern_invalid`: breaks the grammar.
    Invalid,
}

/// The names no create-only folder may receive and no deny may miss:
/// `arti.json`, `app.html`, and an app's entry (decision 15).
pub(crate) const PROTECTED: [&str; 2] = ["arti.json", "app.html"];

/// The instructions coding agents read by name where they work, at any
/// depth, which no grant that is not theirs writes (decision 40).
pub(crate) const AGENT_INSTRUCTIONS: [&str; 5] = [
    "AGENTS.md",
    "AGENT.md",
    "CLAUDE.md",
    "CLAUDE.local.md",
    "GEMINI.md",
];

/// A compiled pattern.
#[derive(Debug, Clone)]
pub(crate) struct Pattern {
    text: String,
    /// Matches exact bytes.
    exact: Regex,
    /// Matches folded text (`fold`), where `?` also takes the combining
    /// marks that follow a character.
    folded: Regex,
    /// Whether the pattern is `**` alone, the one that matches the folder
    /// it applies to.
    matches_empty: bool,
}

/// One piece of a segment.
#[derive(Debug, Clone, PartialEq)]
enum Piece {
    Literal(String),
    Star,
    One,
}

/// One segment of a pattern.
#[derive(Debug, Clone, PartialEq)]
enum Segment {
    AnySegments,
    Pieces(Vec<Piece>),
}

impl Pattern {
    pub(crate) fn parse(text: &str) -> Result<Pattern, PatternError> {
        Pattern::build(text, true)
    }

    /// A pattern that matches `text` alone: `*` and `?` in it are literal.
    pub(crate) fn literal(text: &str) -> Result<Pattern, PatternError> {
        Pattern::build(text, false)
    }

    /// A pattern that matches `text`, taken literally, and everything
    /// below it: a folder and all it holds.
    pub(crate) fn literal_and_below(text: &str) -> Result<Pattern, PatternError> {
        let mut pattern = Pattern::build(text, false)?;
        let mut segments = Vec::new();
        for segment in text.split('/') {
            segments.push(parse_segment(segment, false)?);
        }
        segments.push(Segment::AnySegments);
        pattern.text.push_str("/**");
        pattern.exact = compile(&segments, false)?;
        pattern.folded = compile(&segments, true)?;
        Ok(pattern)
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.text
    }

    /// Whether `rel`, relative to the folder the pattern applies to, matches
    /// byte for byte: how allows match.
    pub(crate) fn matches(&self, rel: &str) -> bool {
        if rel.is_empty() {
            return self.matches_empty;
        }
        self.exact.is_match(rel)
    }

    /// Whether `rel` matches as written or as any spelling a filesystem that
    /// ignores case and normalization would treat as the same: how denies
    /// match.
    pub(crate) fn matches_any_spelling(&self, rel: &str) -> bool {
        self.matches(rel) || (!rel.is_empty() && self.folded.is_match(&fold(rel)))
    }

    fn build(text: &str, wildcards: bool) -> Result<Pattern, PatternError> {
        if u64::try_from(text.len()).map_or(true, |len| len > PATTERN_MAX_BYTES) {
            return Err(PatternError::TooLong);
        }
        // Braces are reserved in the grammar; a literal has no grammar, and
        // `{` and `}` are ordinary in file names.
        if wildcards && text.contains(['{', '}']) {
            return Err(PatternError::Invalid);
        }
        let mut segments: Vec<Segment> = Vec::new();
        for segment in text.split('/') {
            let parsed = parse_segment(segment, wildcards)?;
            // `**/**` is `**`.
            if !(parsed == Segment::AnySegments && segments.last() == Some(&Segment::AnySegments)) {
                segments.push(parsed);
            }
        }
        let matches_empty = segments == [Segment::AnySegments];
        Ok(Pattern {
            text: text.to_owned(),
            exact: compile(&segments, false)?,
            folded: compile(&segments, true)?,
            matches_empty,
        })
    }
}

/// Parses one segment, checking its literal parts against the rel rules by
/// standing a letter in for each wildcard.
fn parse_segment(segment: &str, wildcards: bool) -> Result<Segment, PatternError> {
    if wildcards && segment == "**" {
        return Ok(Segment::AnySegments);
    }
    if wildcards && segment.contains("**") {
        return Err(PatternError::Invalid);
    }
    let stand_in: String = segment
        .chars()
        .map(|c| {
            if wildcards && matches!(c, '*' | '?') {
                'x'
            } else {
                c
            }
        })
        .collect();
    match Rel::parse(&stand_in) {
        Ok(rel) if !rel.is_root() && rel.segments().count() == 1 => {}
        _ => return Err(PatternError::Invalid),
    }
    let mut pieces = Vec::new();
    let mut literal = String::new();
    for c in segment.chars() {
        let wildcard = match c {
            '*' if wildcards => Some(Piece::Star),
            '?' if wildcards => Some(Piece::One),
            _ => None,
        };
        match wildcard {
            Some(piece) => {
                if !literal.is_empty() {
                    pieces.push(Piece::Literal(std::mem::take(&mut literal)));
                }
                pieces.push(piece);
            }
            None => literal.push(c),
        }
    }
    if !literal.is_empty() {
        pieces.push(Piece::Literal(literal));
    }
    Ok(Segment::Pieces(pieces))
}

/// A regex over whole rels. `**` carries its own separators: leading
/// `(?:[^/]+/)*`, trailing `(?:/[^/]+)*`, inner `/(?:[^/]+/)*`.
fn compile(segments: &[Segment], folded: bool) -> Result<Regex, PatternError> {
    let mut source = String::from("^");
    let last = segments.len().saturating_sub(1);
    for (i, segment) in segments.iter().enumerate() {
        match segment {
            Segment::AnySegments if segments.len() == 1 => source.push_str("(?:[^/]+(?:/[^/]+)*)?"),
            Segment::AnySegments if i == 0 => source.push_str("(?:[^/]+/)*"),
            Segment::AnySegments if i == last => source.push_str("(?:/[^/]+)*"),
            Segment::AnySegments => source.push_str("/(?:[^/]+/)*"),
            Segment::Pieces(pieces) => {
                if i > 0 && segments[i - 1] != Segment::AnySegments {
                    source.push('/');
                }
                for piece in pieces {
                    match piece {
                        Piece::Star => source.push_str("[^/]*"),
                        Piece::One if folded => source.push_str("[^/]\\p{M}*"),
                        Piece::One => source.push_str("[^/]"),
                        Piece::Literal(text) if folded => {
                            source.push_str(&regex::escape(&fold(text)))
                        }
                        Piece::Literal(text) => source.push_str(&regex::escape(text)),
                    }
                }
            }
        }
    }
    source.push('$');
    Regex::new(&source).map_err(|_| PatternError::Invalid)
}

/// Canonical caseless form: NFD, default case folding, NFD again. Two
/// names a filesystem that ignores case and normalization treats as one
/// fold to the same text.
pub(crate) fn fold(text: &str) -> String {
    text.chars().nfd().default_case_fold().nfd().collect()
}

/// Literal patterns for the protected names and an app's entry, for
/// excludes, without duplicates.
pub(crate) fn protected(entry: Option<&str>) -> Vec<Pattern> {
    let mut names: Vec<&str> = PROTECTED.to_vec();
    if let Some(entry) = entry.filter(|e| !PROTECTED.contains(e)) {
        names.push(entry);
    }
    names
        .into_iter()
        .filter_map(|name| Pattern::literal(name).ok())
        .collect()
}

#[cfg(any(test, fuzzing))]
pub(crate) mod check;
#[cfg(test)]
mod tests;
