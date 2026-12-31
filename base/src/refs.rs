//! `base/ref`: source ids, Refs, and portable relative paths — parse,
//! format, compare (`spec/refs-and-storage.md` §1–2, `spec/format.md` §5).
//!
//! The module is `refs` because `ref` is a Rust keyword. It is pure: no
//! filesystem and no clock. Every Ref and rel the core or a companion
//! stores or returns is built here, never by string concatenation
//! elsewhere, and none is ever folded or normalized: identity is the exact
//! bytes.

use crate::limits::{REL_MAX_BYTES, SEGMENT_MAX_BYTES};
use std::cmp::Ordering;
use std::fmt;

/// Why a source id, rel, or Ref was refused. Every variant is the API
/// reason `invalid_ref` (`spec/api.md` §5); the variant names the rule.
/// Messages never echo the input, which may be an absolute native path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefError {
    /// A Ref without the `:` that ends its source id.
    MissingSource,
    /// A source id outside `^[a-z0-9][a-z0-9-]{0,31}$`.
    SourceId,
    /// A well-formed source id that names no source.
    UnknownSource,
    /// An empty rel or name.
    Empty,
    /// A rel longer than `RelMaxBytes`.
    TooLong,
    /// A NUL or other C0 control character.
    Control,
    /// A backslash.
    Backslash,
    /// A rel that starts with `/`.
    Absolute,
    /// A rel that ends with `/`.
    TrailingSlash,
    /// Two `/` in a row.
    EmptySegment,
    /// A `.` or `..` segment (a whole rel of `.` is the source root).
    DotSegment,
    /// A segment starting with `.`: hidden entries are not addressable.
    Hidden,
    /// A segment longer than `SegmentMaxBytes`.
    SegmentTooLong,
    /// A name to join that holds a `/`.
    NotOneSegment,
}

impl RefError {
    /// Every variant, for tests that must cover them all.
    pub const ALL: [RefError; 14] = [
        RefError::MissingSource,
        RefError::SourceId,
        RefError::UnknownSource,
        RefError::Empty,
        RefError::TooLong,
        RefError::Control,
        RefError::Backslash,
        RefError::Absolute,
        RefError::TrailingSlash,
        RefError::EmptySegment,
        RefError::DotSegment,
        RefError::Hidden,
        RefError::SegmentTooLong,
        RefError::NotOneSegment,
    ];
}

impl fmt::Display for RefError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RefError::MissingSource => "a Ref is <source id>:<rel>",
            RefError::SourceId => {
                "a source id is 1 to 32 of a-z, 0-9, and -, starting with a letter or digit"
            }
            RefError::UnknownSource => "no source has this id",
            RefError::Empty => "a rel or name is empty",
            RefError::TooLong => "a rel is longer than RelMaxBytes",
            RefError::Control => "a rel contains a control character",
            RefError::Backslash => "a rel contains a backslash",
            RefError::Absolute => "a rel starts with /",
            RefError::TrailingSlash => "a rel ends with /",
            RefError::EmptySegment => "a rel has an empty segment",
            RefError::DotSegment => "a rel has a . or .. segment",
            RefError::Hidden => "a rel has a hidden segment (starting with .)",
            RefError::SegmentTooLong => "a segment is longer than SegmentMaxBytes",
            RefError::NotOneSegment => "a name holds a /",
        })
    }
}

impl std::error::Error for RefError {}

/// The id of a source: `^[a-z0-9][a-z0-9-]{0,31}$`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceId(String);

impl SourceId {
    /// The longest source id, in bytes.
    const MAX_LEN: usize = 32;
    const MAIN: &'static str = "main";

    /// The workspace's id, reserved.
    pub fn main() -> SourceId {
        SourceId(SourceId::MAIN.to_owned())
    }

    pub fn parse(text: &str) -> Result<SourceId, RefError> {
        validate_source_id(text)?;
        Ok(SourceId(text.to_owned()))
    }

    pub fn is_main(&self) -> bool {
        self.0 == SourceId::MAIN
    }

    /// The id of a root the core opens for itself.
    pub fn own(root: OwnRoot) -> SourceId {
        SourceId(root.id().to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A root the core opens for itself, outside every mounted source. Each
/// goes by an id of its own, named here once; a Ref under one is never
/// sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnRoot {
    /// Machine state's folder (`spec/refs-and-storage.md` §6).
    State,
    /// Machine state's `history/` (`spec/refs-and-storage.md` §8).
    History,
    /// Machine state's `diagnostics/` (`spec/refs-and-storage.md` §9).
    Diagnostics,
    /// The workspace's `.artidir/`, which only the core's settings reach.
    Prefs,
    /// A folder `check` reads as a root of its own (`spec/cli.md` §2).
    Check,
    /// The folder `scaffold` writes a template into, and the one `adopt`
    /// reads a page from.
    Scaffold,
    /// The agent skill where agents read it, which `doctor` compares.
    Skills,
    /// Machine state's `proposals/` (`spec/refs-and-storage.md` §10).
    Proposals,
}

impl OwnRoot {
    /// Every root the core opens for itself.
    pub const ALL: [OwnRoot; 8] = [
        OwnRoot::State,
        OwnRoot::History,
        OwnRoot::Diagnostics,
        OwnRoot::Prefs,
        OwnRoot::Check,
        OwnRoot::Scaffold,
        OwnRoot::Skills,
        OwnRoot::Proposals,
    ];

    /// Its source id, which the grammar of one accepts.
    pub fn id(self) -> &'static str {
        match self {
            OwnRoot::State => "state",
            OwnRoot::History => "history",
            OwnRoot::Diagnostics => "diagnostics",
            OwnRoot::Prefs => "prefs",
            OwnRoot::Check => "check",
            OwnRoot::Scaffold => "scaffold",
            OwnRoot::Skills => "skills",
            OwnRoot::Proposals => "proposals",
        }
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A portable relative path (`spec/format.md` §5), or `.` for the root of
/// its source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rel(String);

impl Rel {
    const ROOT: &'static str = ".";

    /// The root of a source.
    pub fn root() -> Rel {
        Rel(Rel::ROOT.to_owned())
    }

    pub fn parse(text: &str) -> Result<Rel, RefError> {
        if text == Rel::ROOT {
            return Ok(Rel::root());
        }
        validate_rel(text)?;
        Ok(Rel(text.to_owned()))
    }

    pub fn is_root(&self) -> bool {
        self.0 == Rel::ROOT
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The segments from the root down; none for the root.
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        let path = if self.is_root() { "" } else { self.0.as_str() };
        path.split('/').filter(|s| !s.is_empty())
    }

    /// The last segment; none for the root.
    pub fn name(&self) -> Option<&str> {
        self.segments().last()
    }

    /// The rel one segment up: the root for a single segment, none for the
    /// root.
    pub fn parent(&self) -> Option<Rel> {
        if self.is_root() {
            return None;
        }
        Some(match self.0.rsplit_once('/') {
            Some((parent, _)) => Rel(parent.to_owned()),
            None => Rel::root(),
        })
    }

    /// The rel of the entry `name` inside this one. `name` is one segment
    /// and follows the same rules, and the result stays within
    /// `RelMaxBytes`.
    pub fn join(&self, name: &str) -> Result<Rel, RefError> {
        if name.contains('/') {
            return Err(RefError::NotOneSegment);
        }
        validate_rel(name)?;
        let joined = if self.is_root() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.0)
        };
        if exceeds(joined.len(), REL_MAX_BYTES) {
            return Err(RefError::TooLong);
        }
        Ok(Rel(joined))
    }

    /// The rel of `rel`, relative to this one, joined below it segment by
    /// segment, within `RelMaxBytes`.
    pub fn join_rel(&self, rel: &Rel) -> Result<Rel, RefError> {
        rel.segments()
            .try_fold(self.clone(), |joined, segment| joined.join(segment))
    }

    /// The part of this rel below `root`, which it must be within: none for
    /// `root` itself or a rel outside it.
    pub fn below(&self, root: &Rel) -> Option<Rel> {
        if !self.is_within(root) || self == root {
            return None;
        }
        let rest = if root.is_root() {
            self.as_str()
        } else {
            self.as_str().get(root.as_str().len() + 1..)?
        };
        Rel::parse(rest).ok()
    }

    /// Whether this rel is `root` or below it, compared by whole segments and
    /// exact bytes.
    pub fn is_within(&self, root: &Rel) -> bool {
        if root.is_root() || self == root {
            return true;
        }
        self.0
            .strip_prefix(root.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
    }
}

impl fmt::Display for Rel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A Ref: `<sourceId>:<rel>` (`spec/refs-and-storage.md` §2). Equality,
/// ordering, and hashing follow the canonical text byte for byte.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Ref {
    source: SourceId,
    rel: Rel,
}

impl Ref {
    pub fn new(source: SourceId, rel: Rel) -> Ref {
        Ref { source, rel }
    }

    /// Parses a Ref by its grammar alone. Requests name sources, so they
    /// parse with [`Ref::parse_known`].
    pub fn parse(text: &str) -> Result<Ref, RefError> {
        let (source, rel) = text.split_once(':').ok_or(RefError::MissingSource)?;
        Ok(Ref {
            source: SourceId::parse(source)?,
            rel: Rel::parse(rel)?,
        })
    }

    /// Parses a Ref and refuses a source id that `known` does not accept.
    pub fn parse_known(text: &str, known: impl Fn(&SourceId) -> bool) -> Result<Ref, RefError> {
        let parsed = Ref::parse(text)?;
        if known(&parsed.source) {
            Ok(parsed)
        } else {
            Err(RefError::UnknownSource)
        }
    }

    pub fn source(&self) -> &SourceId {
        &self.source
    }

    pub fn rel(&self) -> &Rel {
        &self.rel
    }

    /// The Ref of the entry `name` inside this one, in the same source, as
    /// [`Rel::join`] joins it.
    pub fn join(&self, name: &str) -> Result<Ref, RefError> {
        Ok(Ref::new(self.source.clone(), self.rel.join(name)?))
    }

    /// The Ref of `rel` inside this one, in the same source, as
    /// [`Rel::join_rel`] joins it.
    pub fn join_rel(&self, rel: &Rel) -> Result<Ref, RefError> {
        Ok(Ref::new(self.source.clone(), self.rel.join_rel(rel)?))
    }

    /// The canonical text as bytes, without allocating.
    fn text_bytes(&self) -> impl Iterator<Item = u8> + '_ {
        self.source
            .0
            .bytes()
            .chain(std::iter::once(b':'))
            .chain(self.rel.0.bytes())
    }
}

impl Ord for Ref {
    fn cmp(&self, other: &Ref) -> Ordering {
        self.text_bytes().cmp(other.text_bytes())
    }
}

impl PartialOrd for Ref {
    fn partial_cmp(&self, other: &Ref) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.source, self.rel)
    }
}

/// Percent-encodes `text` for a URI (RFC 3986 §2.1): every byte as
/// `%XX` but the unreserved characters and the ASCII ones in `kept`, as
/// `/` in a path or the `:` of a Ref.
pub fn percent_encode(text: &str, kept: &[u8]) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric()
            || b"-._~".contains(&byte)
            || (byte.is_ascii() && kept.contains(&byte))
        {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Decodes `%XX` escapes; none for a malformed escape or bytes that are
/// not UTF-8.
pub fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        if byte == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(byte);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether `len` bytes is more than `limit`.
fn exceeds(len: usize, limit: u64) -> bool {
    u64::try_from(len).map_or(true, |len| len > limit)
}

/// `^[a-z0-9][a-z0-9-]{0,31}$`.
fn validate_source_id(text: &str) -> Result<(), RefError> {
    let bytes = text.as_bytes();
    let first_ok = bytes
        .first()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    let rest_ok = bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-');
    if first_ok && rest_ok && bytes.len() <= SourceId::MAX_LEN {
        Ok(())
    } else {
        Err(RefError::SourceId)
    }
}

/// The rules of `spec/format.md` §5 for a rel other than the root `.`,
/// checked in a fixed order so each input names one rule: length, then
/// characters, then the shape of the path, then each segment.
fn validate_rel(text: &str) -> Result<(), RefError> {
    if text.is_empty() {
        return Err(RefError::Empty);
    }
    if exceeds(text.len(), REL_MAX_BYTES) {
        return Err(RefError::TooLong);
    }
    if text.chars().any(|c| c < '\u{20}') {
        return Err(RefError::Control);
    }
    if text.contains('\\') {
        return Err(RefError::Backslash);
    }
    if text.starts_with('/') {
        return Err(RefError::Absolute);
    }
    if text.ends_with('/') {
        return Err(RefError::TrailingSlash);
    }
    for segment in text.split('/') {
        if segment.is_empty() {
            return Err(RefError::EmptySegment);
        }
        if segment == "." || segment == ".." {
            return Err(RefError::DotSegment);
        }
        if segment.starts_with('.') {
            return Err(RefError::Hidden);
        }
        if exceeds(segment.len(), SEGMENT_MAX_BYTES) {
            return Err(RefError::SegmentTooLong);
        }
    }
    Ok(())
}

#[cfg(any(test, fuzzing))]
pub mod check;
#[cfg(test)]
mod tests;
