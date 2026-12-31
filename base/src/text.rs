//! Text a person reads: a name or text someone else wrote, shown where a
//! person reads it. One rule judges each of its characters
//! (`spec/cli.md` §2): what moves or hides text is written out, escaped
//! where text is shown as a terminal shows it and dropped where it is
//! cleaned, and the few invisible characters that mean something where
//! they stand are kept there: a variation selector after a character
//! Unicode gives emoji variation sequences, a joiner or a non-joiner
//! between a virama and a letter, a non-joiner between letters that join,
//! a joiner inside an emoji sequence, and the tags of the three flags
//! Unicode recommends. A report printed without `--json`, a writer's
//! declared name in history, an app's name in an MCP tool's description, a
//! tile's line, and what `artidir-run` prints and writes in a run record's
//! note each follow it.
//! The tables come from Unicode's data (`tables`, written by `cargo xtask
//! gen`), and the windows run the same ones.

use std::str::Chars;

mod tables;
#[cfg(test)]
mod tests;

use tables::{
    DEFAULT_IGNORABLE, EMOJI_MODIFIER, EXTENDED_PICTOGRAPHIC, FLAG_BASE, FLAG_TAGS, JOINED_LETTERS,
    JOINING_DUAL, JOINING_LEFT, JOINING_RIGHT, JOINING_TRANSPARENT, KEYCAP_BASES, LETTER,
    NEVER_KEPT, VARIATION_BASES, VIRAMA,
};

/// What the rule does with a character of a text a person reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// Shown as it is.
    Kept,
    /// Written out: escaped where text is shown as a terminal shows it,
    /// dropped where it is cleaned.
    Out,
}

/// Each character of `text`, with what the rule does with it.
pub fn judged(text: &str) -> Judged<'_> {
    Judged {
        rest: text.chars(),
        before: None,
        before_that: None,
        joins: false,
        flag: 0,
    }
}

/// The characters of a text, each with its [`Fate`]: see [`judged`].
#[derive(Clone, Debug)]
pub struct Judged<'a> {
    rest: Chars<'a>,
    /// The character before, when it was kept: a character written out is
    /// no base of anything, and breaks every sequence it stands in.
    before: Option<char>,
    /// The character before that one, when both were kept.
    before_that: Option<char>,
    /// Whether the last kept character that is not transparent joins on
    /// its left (Joining_Type L or D), with only kept transparent
    /// characters after it.
    joins: bool,
    /// How many of a flag's tags are still to be kept.
    flag: usize,
}

impl Iterator for Judged<'_> {
    type Item = (char, Fate);

    fn next(&mut self) -> Option<(char, Fate)> {
        let c = self.rest.next()?;
        let fate = if self.flag > 0 {
            self.flag -= 1;
            Fate::Kept
        } else {
            self.fate(c)
        };
        if fate == Fate::Kept {
            if c == FLAG_BASE {
                self.flag = flag_tags(self.rest.as_str());
            }
            if !holds(JOINING_TRANSPARENT, c) {
                self.joins = holds(JOINING_LEFT, c) || holds(JOINING_DUAL, c);
            }
            self.before_that = self.before;
            self.before = Some(c);
        } else {
            self.joins = false;
            self.before = None;
            self.before_that = None;
        }
        Some((c, fate))
    }
}

impl Judged<'_> {
    /// What the rule does with `c`, the next character, from the kept
    /// characters before it and the text after it.
    fn fate(&self, c: char) -> Fate {
        let kept = match c {
            // A variation selector right after a character with emoji
            // variation sequences; after a keycap's base only U+FE0F, and
            // only in the keycap, before U+20E3, the one sequence Unicode
            // defines there, so a number carries none.
            '\u{fe0e}' | '\u{fe0f}' => self.before.is_some_and(|base| {
                holds(VARIATION_BASES, base)
                    && (!holds(KEYCAP_BASES, base)
                        || (c == '\u{fe0f}' && self.rest.clone().next() == Some('\u{20e3}')))
            }),
            // RFC 5892's CONTEXTJ: between a virama and a letter, or
            // between a letter that joins on its left and one that joins
            // on its right, with only transparent characters between.
            '\u{200c}' => self.between_virama_and_letter() || (self.joins && self.joins_ahead()),
            // Between a virama and a letter; after a consonant and virama
            // it makes a letter of; or inside an emoji sequence: a
            // pictograph before, through its U+FE0F or a skin tone, and
            // one after.
            '\u{200d}' => {
                self.between_virama_and_letter()
                    || self.makes_a_letter()
                    || (self.after_pictograph()
                        && self
                            .rest
                            .clone()
                            .next()
                            .is_some_and(|next| holds(EXTENDED_PICTOGRAPHIC, next)))
            }
            c => !moves_or_hides(c),
        };
        if kept { Fate::Kept } else { Fate::Out }
    }

    /// Whether the kept character before is a virama and the next is a
    /// letter the rule keeps. RFC 5892 keeps a joiner after a virama
    /// whatever follows. At a word's end, or before a letter that is
    /// written out, as a Hangul filler, it draws a form of its own where
    /// the font has one, as a Devanagari half form, and nothing where it
    /// has none, as in Tamil; the rule cannot tell which, so there it
    /// would carry a choice of three a reader may not see, and is written
    /// out. Before any letter it is kept, so also where it chooses nothing
    /// drawn: before a letter of another script, as U+0915 U+094D U+200C
    /// U+0061, and after Thai's phinthu, as U+0E1A U+0E3A U+200C U+0E01.
    /// That residual, about 1.6 bits for each virama left showing, is
    /// accepted; matching the two letters' scripts, which takes Script and
    /// Script_Extensions data, would close the first.
    fn between_virama_and_letter(&self) -> bool {
        self.before.is_some_and(|b| holds(VIRAMA, b))
            && self
                .rest
                .clone()
                .next()
                .is_some_and(|c| holds(LETTER, c) && !moves_or_hides(c))
    }

    /// Whether the two kept characters before are a consonant and its
    /// virama that U+200D makes a letter of, one Unicode later encoded as
    /// one character, as a Malayalam chillu ([`JOINED_LETTERS`]): that
    /// letter draws wherever it stands, at a word's end too.
    fn makes_a_letter(&self) -> bool {
        let (Some(consonant), Some(sign)) = (self.before_that, self.before) else {
            return false;
        };
        JOINED_LETTERS
            .iter()
            .any(|&(c, v, _)| c == consonant && v == sign)
    }

    /// Whether the kept character before is a pictograph, or its U+FE0F
    /// or a skin tone (Emoji_Modifier) after one.
    fn after_pictograph(&self) -> bool {
        match self.before {
            Some(b) if holds(EXTENDED_PICTOGRAPHIC, b) => true,
            Some(b) if b == '\u{fe0f}' || holds(EMOJI_MODIFIER, b) => self
                .before_that
                .is_some_and(|b| holds(EXTENDED_PICTOGRAPHIC, b)),
            _ => false,
        }
    }

    /// Whether the text ahead, past the transparent characters the rule
    /// keeps, starts with a letter that joins on its right
    /// (Joining_Type R or D).
    fn joins_ahead(&self) -> bool {
        self.rest
            .clone()
            .find(|&c| !(holds(JOINING_TRANSPARENT, c) && !moves_or_hides(c)))
            .is_some_and(|c| holds(JOINING_RIGHT, c) || holds(JOINING_DUAL, c))
    }
}

/// How many characters of `rest`, the text after [`FLAG_BASE`], are one of
/// [`FLAG_TAGS`], the tags of England, Scotland, and Wales: none when it
/// starts with none.
fn flag_tags(rest: &str) -> usize {
    FLAG_TAGS
        .iter()
        .find(|tags| rest.starts_with(*tags))
        .map_or(0, |tags| tags.chars().count())
}

/// Whether `c` lies in one of `table`'s runs.
fn holds(table: &[(u32, u32)], c: char) -> bool {
    let c = u32::from(c);
    table
        .binary_search_by(|&(first, last)| {
            if last < c {
                std::cmp::Ordering::Less
            } else if first > c {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// Whether `c` is written out wherever it stands, but for where [`judged`]
/// keeps it: a control character (C0, DEL, and C1, which hold the escape
/// and the line breaks a terminal acts on), a line or paragraph separator,
/// a default-ignorable code point (one a renderer that does not support it
/// draws as nothing: the bidirectional marks, embeddings, overrides, and
/// isolates, which reorder what follows; the invisible characters, as the
/// soft hyphen, the zero width space, the joiners, the word joiner, the
/// byte order mark, the variation selectors, the tags, and the Hangul
/// fillers), or an interlinear annotation character, which hides the text
/// it annotates.
///
/// Each comes from Unicode's data (`tables`): the controls, the
/// separators, and the annotation characters are [`NEVER_KEPT`], and the
/// default-ignorable code points [`DEFAULT_IGNORABLE`], its reserved ones
/// included, so one assigned later is in already.
fn moves_or_hides(c: char) -> bool {
    holds(NEVER_KEPT, c) || holds(DEFAULT_IGNORABLE, c)
}

/// `text` as a terminal shows it safely: each character the rule writes
/// out written as `\n`, `\r`, `\t`, or `\u{…}` in lowercase hex.
pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (c, fate) in judged(text) {
        match (c, fate) {
            (c, Fate::Kept) => out.push(c),
            ('\n', _) => out.push_str("\\n"),
            ('\r', _) => out.push_str("\\r"),
            ('\t', _) => out.push_str("\\t"),
            (c, Fate::Out) => out.push_str(&format!("\\u{{{:x}}}", u32::from(c))),
        }
    }
    out
}

/// `text` as one line a window may show: a line break or a tab is a
/// space, and every other character the rule writes out is dropped.
pub fn cleaned(text: &str) -> String {
    judged(text)
        .filter_map(|(c, fate)| match (c, fate) {
            (c, Fate::Kept) => Some(c),
            ('\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}', _) => Some(' '),
            (_, Fate::Out) => None,
        })
        .collect()
}

/// The characters of `text` the rule keeps. Text cut after it was cleaned
/// is cleaned again with this: a cut can leave a joiner without what it
/// joins, or a flag without all its tags.
pub fn kept(text: &str) -> String {
    judged(text)
        .filter(|&(_, fate)| fate == Fate::Kept)
        .map(|(c, _)| c)
        .collect()
}

/// The key two names are matched by: `text` without the characters the
/// rule keeps only where they stand or never — every default-ignorable
/// code point, the joiners, selectors, and tags among them, every control
/// character, U+2028, U+2029, and the interlinear annotation characters.
/// A name kept by a rule that kept fewer selectors, as a core of an
/// earlier Unicode with fewer variation bases did, has the key of the
/// name kept now; so do names a reader tells apart only by what it
/// removes, as the three flags, which keep U+1F3F4 alone. The key holds
/// for every assigned character, and the default-ignorable ranges are
/// reserved, but a format character Unicode assigns later outside them
/// would change the key of a name kept with it before.
pub fn key(text: &str) -> String {
    text.chars().filter(|&c| !moves_or_hides(c)).collect()
}

/// `text` cut to at most `max` characters, its last one `…` when cut.
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}
