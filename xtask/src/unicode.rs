//! The tables of the rule that shows text a person reads (`spec/cli.md`
//! §2, `base/src/text.rs`), from the Unicode data files kept in
//! `xtask/unicode/` (its README): the characters it writes out wherever
//! they stand and the default-ignorable ones, the characters with emoji
//! variation sequences, the Extended_Pictographic ones, the skin tones,
//! the viramas, the letters, the characters of each Joining_Type the rule
//! asks about, the bases of the keycaps, the tags of the flags Unicode
//! recommends, and the consonants a joiner after their virama makes a
//! letter of. `cargo xtask gen`
//! writes them in Rust for `artidir-base` and in Swift beside the Swift
//! client, so the core and the windows run one table, and `cargo xtask
//! check` fails when either is stale. Nothing is fetched: each data file
//! is the one Unicode published for [`VERSION`], held to its digest. It
//! also copies the rule's outcomes, the cases its tests read, beside the
//! Swift tables, so each window tests its rule against the same cases.

use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

/// The data files' folder.
pub const DATA: &str = "xtask/unicode";
/// The Rust tables, a module of `base/text`.
pub const RUST: &str = "base/src/text/tables.rs";
/// The Swift tables, beside the Swift client: each window compiles a copy
/// it checks against this one.
pub const SWIFT: &str = "clients/swift/TextTables.swift";
/// The rule's outcomes, case by case, written by hand beside its tests.
pub const VECTORS: &str = "base/src/text/vectors.txt";
/// Their copy beside the Swift tables, for each window's tests.
pub const SWIFT_VECTORS: &str = "clients/swift/TextVectors.txt";
/// The version of Unicode the files are of.
pub const VERSION: &str = "18.0.0";
/// The version of Unicode's emoji that `emoji-test.txt` names, the one of
/// [`VERSION`].
pub const EMOJI_VERSION: &str = "18.0";

/// Each data file, the SHA-256 digest of the file Unicode published, and
/// the version its header names (`UnicodeData.txt` names none).
const FILES: [(&str, &str, Option<&str>); 6] = [
    (
        "UnicodeData.txt",
        "0736451de439ae7baf1425136617da495e09ee5afbe6e394374db7009ea08950",
        None,
    ),
    (
        "ArabicShaping.txt",
        "8ccde4ebd070500a68e8bcb9d5514522fb0bebe57b9ebad3ff925b8e1e669f83",
        Some(VERSION),
    ),
    (
        "emoji-data.txt",
        "80d00f8e616a0ef27fd6b8de3b758c06383b5d917e2977709578e68baf733bf1",
        Some(VERSION),
    ),
    (
        "emoji-variation-sequences.txt",
        "ff1707564aa1f1b2fcf4ec92d609d4cb26940bc0d4dcf07f5328ad6879e84da3",
        Some(VERSION),
    ),
    (
        "DerivedCoreProperties.txt",
        "09c928886a178fcafd93c29e4bd59073a058e5a100b716d425cb563ab50f68c9",
        Some(VERSION),
    ),
    (
        "emoji-test.txt",
        "8f3735cda1f92a779d78af67cf86066bb1f07143dc22f2ac29394d9bc57ab21a",
        Some(EMOJI_VERSION),
    ),
];

/// Each consonant and virama that U+200D after them made a letter of,
/// before Unicode encoded that letter as one character, and the letter:
/// Bengali's khanda ta and five of Malayalam's chillus. No data file lists
/// them. The Unicode Standard 18.0 names each in chapter 12: the Khanda
/// Ta paragraph under Bengali says the standard before 4.1 recommended
/// <U+09A4, U+09CD, U+200D> for U+09CE, and Table 12-43, "Legacy
/// Encoding of Malayalam Chillus", gives the sequences for U+0D7A to
/// U+0D7E alone; the other chillus, U+0D7F among them, are only atomic
/// characters, and a joiner after their consonant and virama means
/// nothing. The generator checks each against `UnicodeData.txt`.
const JOINED_LETTERS: [(u32, u32, u32); 6] = [
    (0x09A4, 0x09CD, 0x09CE), // BENGALI LETTER KHANDA TA
    (0x0D23, 0x0D4D, 0x0D7A), // MALAYALAM LETTER CHILLU NN
    (0x0D28, 0x0D4D, 0x0D7B), // MALAYALAM LETTER CHILLU N
    (0x0D30, 0x0D4D, 0x0D7C), // MALAYALAM LETTER CHILLU RR
    (0x0D32, 0x0D4D, 0x0D7D), // MALAYALAM LETTER CHILLU L
    (0x0D33, 0x0D4D, 0x0D7E), // MALAYALAM LETTER CHILLU LL
];

/// One table: its name in each language, what it holds, and its runs of
/// code points, each its first and last, sorted.
struct Table {
    rust: &'static str,
    swift: &'static str,
    doc: &'static str,
    runs: Vec<(u32, u32)>,
}

/// The flags Unicode recommends that are tag sequences: the base each
/// begins with, and the tags after it of each, through its cancel tag.
struct Flags {
    base: u32,
    tags: Vec<Vec<u32>>,
}

/// The three files and the text each should hold: the tables in Rust and
/// in Swift, and the copy of the rule's outcomes.
pub fn outputs(root: &Path) -> Result<[(String, String); 3], String> {
    let tables = tables(root)?;
    let flags = flags(root)?;
    Ok([
        (RUST.to_owned(), rust(&tables, &flags)),
        (SWIFT.to_owned(), swift(&tables, &flags)),
        (SWIFT_VECTORS.to_owned(), vectors(root)?),
    ])
}

/// The copy of the rule's outcomes: [`VECTORS`] word for word, under a
/// line that says where it comes from.
fn vectors(root: &Path) -> Result<String, String> {
    let text = fs::read_to_string(root.join(VECTORS)).map_err(|e| format!("{VECTORS}: {e}"))?;
    Ok(format!(
        "# A copy of `{VECTORS}` in the core's repository,\n# written by `cargo xtask gen`: edit that file, never this one.\n#\n{text}"
    ))
}

/// A data file's text, refused when its digest is not the one pinned, or
/// its header does not name the version pinned for it.
fn read(root: &Path, name: &str) -> Result<String, String> {
    let (_, digest, version) = FILES
        .iter()
        .find(|(n, _, _)| *n == name)
        .ok_or_else(|| format!("{name} is not one of the data files"))?;
    let path = root.join(DATA).join(name);
    let bytes = fs::read(&path).map_err(|e| format!("{DATA}/{name}: {e}"))?;
    let found: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if found != *digest {
        return Err(format!(
            "{DATA}/{name} is not the file Unicode published for {VERSION}: its SHA-256 is {found}"
        ));
    }
    let text = String::from_utf8(bytes).map_err(|e| format!("{DATA}/{name}: {e}"))?;
    if let Some(version) = version {
        let named = text.lines().take(12).any(|line| {
            line == format!("# Version: {version}")
                || line == format!("# {}-{version}.txt", name.trim_end_matches(".txt"))
        });
        if !named {
            return Err(format!("{DATA}/{name} does not name version {version}"));
        }
    }
    Ok(text)
}

/// The data lines of a file: each without its comment, trimmed, split at
/// `;`, blank ones left out.
fn fields(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines()
        .map(|line| line.split('#').next().unwrap_or("").trim())
        .filter(|line| !line.is_empty())
        .map(|line| line.split(';').map(str::trim).collect())
}

fn hex(text: &str) -> Result<u32, String> {
    u32::from_str_radix(text, 16).map_err(|_| format!("not a code point: {text:?}"))
}

/// `first..last` or one code point.
fn range(text: &str) -> Result<(u32, u32), String> {
    match text.split_once("..") {
        Some((a, b)) => Ok((hex(a)?, hex(b)?)),
        None => hex(text).map(|c| (c, c)),
    }
}

/// The runs of a set of code points.
fn runs(set: &BTreeSet<u32>) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &c in set {
        match out.last_mut() {
            Some((_, last)) if *last + 1 == c => *last = c,
            _ => out.push((c, c)),
        }
    }
    out
}

fn tables(root: &Path) -> Result<Vec<Table>, String> {
    // UnicodeData.txt: the general category and the canonical combining
    // class of each character, a range given by its First and Last lines.
    let mut category: BTreeMap<u32, String> = BTreeMap::new();
    let mut virama = BTreeSet::new();
    let mut annotation = BTreeSet::new();
    let mut first: Option<u32> = None;
    for f in fields(&read(root, "UnicodeData.txt")?) {
        let (Some(cp), Some(name), Some(gc), Some(ccc)) = (f.first(), f.get(1), f.get(2), f.get(3))
        else {
            return Err(format!("UnicodeData.txt: a line of {} fields", f.len()));
        };
        let cp = hex(cp)?;
        if name.ends_with(", First>") {
            first = Some(cp);
            continue;
        }
        let from = if name.ends_with(", Last>") {
            first
                .take()
                .ok_or_else(|| format!("UnicodeData.txt: {cp:04X} ends a range none began"))?
        } else {
            cp
        };
        for c in from..=cp {
            category.insert(c, (*gc).to_owned());
            if *ccc == "9" {
                virama.insert(c);
            }
            if name.starts_with("INTERLINEAR ANNOTATION ") {
                annotation.insert(c);
            }
        }
    }
    // Written out wherever they stand: the control characters, which hold
    // the escape and the line breaks a terminal acts on, the line and
    // paragraph separators, and the interlinear annotation characters,
    // which hide the text they annotate.
    let mut never_kept: BTreeSet<u32> = category
        .iter()
        .filter(|(_, gc)| matches!(gc.as_str(), "Cc" | "Zl" | "Zp"))
        .map(|(c, _)| *c)
        .collect();
    never_kept.extend(&annotation);
    for &(consonant, sign, letter) in &JOINED_LETTERS {
        let gc = |c: u32| category.get(&c).map_or("", String::as_str);
        if gc(consonant) != "Lo" || !virama.contains(&sign) || gc(letter) != "Lo" {
            return Err(format!(
                "JOINED_LETTERS: {consonant:04X} {sign:04X} {letter:04X} is not a letter, a virama, \
                 and a letter (UnicodeData.txt)"
            ));
        }
    }

    // DerivedCoreProperties.txt: Default_Ignorable_Code_Point, its reserved
    // code points included.
    let mut ignorable = BTreeSet::new();
    for f in fields(&read(root, "DerivedCoreProperties.txt")?) {
        if f.get(1) == Some(&"Default_Ignorable_Code_Point") {
            let (a, b) = range(f.first().copied().unwrap_or(""))?;
            ignorable.extend(a..=b);
        }
    }

    // ArabicShaping.txt: the Joining_Type of each character it lists; one
    // it does not list is transparent (T) when its general category is
    // Mn, Me, or Cf, and non-joining (U) otherwise.
    let mut joining: BTreeMap<u32, String> = BTreeMap::new();
    for f in fields(&read(root, "ArabicShaping.txt")?) {
        let (Some(cp), Some(kind)) = (f.first(), f.get(2)) else {
            return Err("ArabicShaping.txt: a line without a joining type".into());
        };
        joining.insert(hex(cp)?, (*kind).to_owned());
    }
    let letter: BTreeSet<u32> = category
        .iter()
        .filter(|(_, gc)| gc.starts_with('L'))
        .map(|(c, _)| *c)
        .collect();
    let of = |kind: &str| -> BTreeSet<u32> {
        joining
            .iter()
            .filter(|(_, k)| k.as_str() == kind)
            .map(|(c, _)| *c)
            .collect()
    };
    let mut transparent = of("T");
    transparent.extend(
        category
            .iter()
            .filter(|(c, gc)| matches!(gc.as_str(), "Mn" | "Me" | "Cf") && !joining.contains_key(c))
            .map(|(c, _)| *c),
    );

    // emoji-data.txt: Extended_Pictographic, and Emoji_Modifier, the skin
    // tones.
    let mut pictographic = BTreeSet::new();
    let mut modifier = BTreeSet::new();
    for f in fields(&read(root, "emoji-data.txt")?) {
        let into = match f.get(1) {
            Some(&"Extended_Pictographic") => &mut pictographic,
            Some(&"Emoji_Modifier") => &mut modifier,
            _ => continue,
        };
        let (a, b) = range(f.first().copied().unwrap_or(""))?;
        into.extend(a..=b);
    }

    // emoji-variation-sequences.txt: each base with U+FE0E and U+FE0F,
    // and no other selector.
    let mut selectors: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for f in fields(&read(root, "emoji-variation-sequences.txt")?) {
        let points: Vec<&str> = f
            .first()
            .copied()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        let [base, selector] = points.as_slice() else {
            return Err(format!(
                "emoji-variation-sequences.txt: {points:?} is not a base and a selector"
            ));
        };
        selectors
            .entry(hex(base)?)
            .or_default()
            .insert(hex(selector)?);
    }
    let both: BTreeSet<u32> = [0xFE0E, 0xFE0F].into();
    if let Some((base, _)) = selectors.iter().find(|(_, s)| **s != both) {
        return Err(format!(
            "emoji-variation-sequences.txt: {base:04X} does not have U+FE0E and U+FE0F alone; \
             the rule keeps one table of bases"
        ));
    }
    let bases: BTreeSet<u32> = selectors.into_keys().collect();

    // emoji-test.txt: the bases of the fully-qualified keycaps, each a
    // base, U+FE0F, and U+20E3.
    let mut keycap = BTreeSet::new();
    for points in fully_qualified(&read(root, "emoji-test.txt")?)? {
        if let [base, 0xFE0F, 0x20E3] = points.as_slice() {
            keycap.insert(*base);
        }
    }
    if keycap.is_empty() {
        return Err("emoji-test.txt: no keycap".into());
    }

    Ok(vec![
        Table {
            rust: "NEVER_KEPT",
            swift: "neverKept",
            doc: "Written out wherever they stand (`UnicodeData.txt`): the control characters, \
                  general category Cc, the line and paragraph separators, Zl and Zp, and the \
                  interlinear annotation characters, by their names.",
            runs: runs(&never_kept),
        },
        Table {
            rust: "DEFAULT_IGNORABLE",
            swift: "defaultIgnorable",
            doc: "Default_Ignorable_Code_Point (`DerivedCoreProperties.txt`), its reserved code \
                  points included, so one assigned later is in already: written out but where \
                  the rule keeps a selector, a joiner, or a flag's tags.",
            runs: runs(&ignorable),
        },
        Table {
            rust: "VARIATION_BASES",
            swift: "variationBases",
            doc: "The characters with emoji variation sequences \
                  (`emoji-variation-sequences.txt`): U+FE0E or U+FE0F right after one is kept.",
            runs: runs(&bases),
        },
        Table {
            rust: "KEYCAP_BASES",
            swift: "keycapBases",
            doc: "The bases of the keycaps (`emoji-test.txt`, fully qualified): after one, only \
                  U+FE0F is kept, and only before U+20E3.",
            runs: runs(&keycap),
        },
        Table {
            rust: "EXTENDED_PICTOGRAPHIC",
            swift: "extendedPictographic",
            doc: "Extended_Pictographic (`emoji-data.txt`): a zero width joiner between two is kept.",
            runs: runs(&pictographic),
        },
        Table {
            rust: "EMOJI_MODIFIER",
            swift: "emojiModifier",
            doc: "Emoji_Modifier (`emoji-data.txt`), the skin tones: a zero width joiner after \
                  one that follows a pictograph is kept.",
            runs: runs(&modifier),
        },
        Table {
            rust: "VIRAMA",
            swift: "virama",
            doc: "The viramas, canonical combining class 9 (`UnicodeData.txt`): a joiner or a \
                  non-joiner right after one is kept when a letter follows it.",
            runs: runs(&virama),
        },
        Table {
            rust: "LETTER",
            swift: "letter",
            doc: "The letters, general category Lu, Ll, Lt, Lm, or Lo (`UnicodeData.txt`): \
                  what follows a virama's joiner or non-joiner for it to be kept, when the rule \
                  keeps the letter too.",
            runs: runs(&letter),
        },
        Table {
            rust: "JOINING_LEFT",
            swift: "joiningLeft",
            doc: "Joining_Type L (`ArabicShaping.txt`).",
            runs: runs(&of("L")),
        },
        Table {
            rust: "JOINING_DUAL",
            swift: "joiningDual",
            doc: "Joining_Type D (`ArabicShaping.txt`).",
            runs: runs(&of("D")),
        },
        Table {
            rust: "JOINING_RIGHT",
            swift: "joiningRight",
            doc: "Joining_Type R (`ArabicShaping.txt`).",
            runs: runs(&of("R")),
        },
        Table {
            rust: "JOINING_TRANSPARENT",
            swift: "joiningTransparent",
            doc: "Joining_Type T: those `ArabicShaping.txt` lists as T, and the characters of \
                  general category Mn, Me, or Cf it does not list (`UnicodeData.txt`).",
            runs: runs(&transparent),
        },
    ])
}

/// The code points of each fully-qualified line of `emoji-test.txt`.
fn fully_qualified(text: &str) -> Result<Vec<Vec<u32>>, String> {
    fields(text)
        .filter(|f| f.get(1) == Some(&"fully-qualified"))
        .map(|f| {
            f.first()
                .copied()
                .unwrap_or("")
                .split_whitespace()
                .map(hex)
                .collect()
        })
        .collect()
}

/// The flags of `emoji-test.txt` that are tag sequences, fully qualified:
/// a base, tags U+E0020 to U+E007E, and the cancel tag U+E007F.
fn flags(root: &Path) -> Result<Flags, String> {
    let mut bases = BTreeSet::new();
    let mut tags = Vec::new();
    for points in fully_qualified(&read(root, "emoji-test.txt")?)? {
        if let [base, spelled @ .., 0xE007F] = points.as_slice()
            && !spelled.is_empty()
            && spelled.iter().all(|t| (0xE0020..=0xE007E).contains(t))
        {
            bases.insert(*base);
            tags.push(points[1..].to_vec());
        }
    }
    match bases.into_iter().collect::<Vec<_>>().as_slice() {
        [base] => Ok(Flags { base: *base, tags }),
        other => Err(format!(
            "emoji-test.txt: the tag sequences begin with {other:X?}, not one base; the rule keeps one"
        )),
    }
}

/// The header both files share, as comment lines starting `prefix`.
fn header(prefix: &str) -> String {
    let mut out = String::new();
    for line in [
        "The tables of the rule that shows text a person reads (`spec/cli.md` §2),".to_owned(),
        format!("from the Unicode {VERSION} data files in `xtask/unicode/` of the core's"),
        "repository, © Unicode, Inc., used under the Unicode License V3 kept there.".to_owned(),
        "Written by `cargo xtask gen`: edit the generator or the data, never this file.".to_owned(),
    ] {
        let _ = writeln!(out, "{prefix} {line}");
    }
    out
}

/// `text` as comment lines starting `prefix`, its words wrapped at 80
/// columns.
fn doc(out: &mut String, prefix: &str, text: &str) {
    let mut line = prefix.to_owned();
    for word in text.split_whitespace() {
        if line.len() > prefix.len() && line.chars().count() + 1 + word.chars().count() > 80 {
            let _ = writeln!(out, "{line}");
            line = prefix.to_owned();
        }
        line.push(' ');
        line.push_str(word);
    }
    let _ = writeln!(out, "{line}");
}

/// The runs as lines of `per_line` pairs, each line indented by `indent`.
fn pairs(
    out: &mut String,
    runs: &[(u32, u32)],
    per_line: usize,
    indent: &str,
    pair: fn(u32, u32) -> String,
) {
    for chunk in runs.chunks(per_line) {
        let line: Vec<String> = chunk.iter().map(|&(a, b)| pair(a, b)).collect();
        let _ = writeln!(out, "{indent}{}", line.join(" "));
    }
}

/// What the flag constants hold, in both languages.
const FLAG_BASE_DOC: &str = "The base of the flags Unicode recommends that are tag sequences \
                             (`emoji-test.txt`, fully qualified).";
const FLAG_TAGS_DOC: &str = "The tags after that base of each of those flags, through its cancel \
                             tag U+E007F: they are kept whole after it, and every other tag is \
                             written out.";

const JOINED_LETTERS_DOC: &str = "Each consonant and virama that U+200D after them makes a letter \
                                  Unicode later encoded as one character, and that letter: the \
                                  Bengali khanda ta and the five Malayalam chillus that had such a \
                                  spelling. U+200D after one is \
                                  kept wherever it stands, at a word's end too. Written in the \
                                  generator, which cites The Unicode Standard: no data file lists \
                                  them.";

fn rust(tables: &[Table], flags: &Flags) -> String {
    let mut out = header("//!");
    for table in tables {
        out.push('\n');
        doc(&mut out, "///", table.doc);
        out.push_str("/// Each run of code points, its first and last, sorted.\n");
        out.push_str("#[rustfmt::skip]\n");
        let _ = writeln!(out, "pub(super) const {}: &[(u32, u32)] = &[", table.rust);
        pairs(&mut out, &table.runs, 4, "    ", |a, b| {
            format!("(0x{a:05X}, 0x{b:05X}),")
        });
        out.push_str("];\n");
    }
    out.push('\n');
    doc(&mut out, "///", FLAG_BASE_DOC);
    let _ = writeln!(
        out,
        "pub(super) const FLAG_BASE: char = '\\u{{{:x}}}';",
        flags.base
    );
    out.push('\n');
    doc(&mut out, "///", FLAG_TAGS_DOC);
    out.push_str("#[rustfmt::skip]\npub(super) const FLAG_TAGS: &[&str] = &[\n");
    for tags in &flags.tags {
        let spelled: String = tags.iter().map(|t| format!("\\u{{{t:x}}}")).collect();
        let _ = writeln!(out, "    \"{spelled}\",");
    }
    out.push_str("];\n\n");
    doc(&mut out, "///", JOINED_LETTERS_DOC);
    out.push_str("#[rustfmt::skip]\npub(super) const JOINED_LETTERS: &[(char, char, char)] = &[\n");
    for (consonant, sign, letter) in JOINED_LETTERS {
        let _ = writeln!(
            out,
            "    ('\\u{{{consonant:x}}}', '\\u{{{sign:x}}}', '\\u{{{letter:x}}}'),"
        );
    }
    out.push_str("];\n");
    out
}

fn swift(tables: &[Table], flags: &Flags) -> String {
    let mut out = header("//");
    out.push_str(
        "\n/// Each table holds runs of code points, each its first and its last, one\n\
         /// after the other, sorted.\n\
         public enum TextTables {\n",
    );
    let _ = writeln!(out, "    /// The version of Unicode the tables are of.");
    let _ = writeln!(out, "    public static let unicodeVersion = \"{VERSION}\"");
    for table in tables {
        out.push('\n');
        doc(&mut out, "    ///", table.doc);
        let _ = writeln!(out, "    public static let {}: [UInt32] = [", table.swift);
        pairs(&mut out, &table.runs, 4, "        ", |a, b| {
            format!("0x{a:05X}, 0x{b:05X},")
        });
        out.push_str("    ]\n");
    }
    out.push('\n');
    doc(&mut out, "    ///", FLAG_BASE_DOC);
    let _ = writeln!(
        out,
        "    public static let flagBase: UInt32 = 0x{:05X}",
        flags.base
    );
    out.push('\n');
    doc(&mut out, "    ///", FLAG_TAGS_DOC);
    out.push_str("    public static let flagTags: [[UInt32]] = [\n");
    for tags in &flags.tags {
        let spelled: Vec<String> = tags.iter().map(|t| format!("0x{t:05X}")).collect();
        let _ = writeln!(out, "        [{}],", spelled.join(", "));
    }
    out.push_str("    ]\n\n");
    doc(&mut out, "    ///", JOINED_LETTERS_DOC);
    out.push_str("    public static let joinedLetters: [[UInt32]] = [\n");
    for (consonant, sign, letter) in JOINED_LETTERS {
        let _ = writeln!(
            out,
            "        [0x{consonant:05X}, 0x{sign:05X}, 0x{letter:05X}],"
        );
    }
    out.push_str("    ]\n}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_becomes_its_runs() {
        let set: BTreeSet<u32> = [1, 2, 3, 5, 7, 8].into();
        assert_eq!(runs(&set), vec![(1, 3), (5, 5), (7, 8)]);
        assert_eq!(runs(&BTreeSet::new()), vec![]);
    }

    #[test]
    fn a_data_line_loses_its_comment_and_splits_at_semicolons() {
        let lines: Vec<Vec<&str>> =
            fields("# a comment\n\n0023 FE0E  ; text style;  # (1.1) #\n0600..0605 ; U\n")
                .collect();
        assert_eq!(
            lines,
            vec![vec!["0023 FE0E", "text style", ""], vec!["0600..0605", "U"]]
        );
        assert_eq!(range("0600..0605"), Ok((0x600, 0x605)));
        assert_eq!(range("1F3F4"), Ok((0x1F3F4, 0x1F3F4)));
        assert!(range("x").is_err());
    }

    #[test]
    fn the_kept_files_are_the_ones_pinned_and_give_the_tables_the_rule_names() {
        let root = crate::check::workspace_root();
        let tables = tables(&root).unwrap();
        let has = |name: &str, c: u32| {
            tables
                .iter()
                .find(|t| t.rust == name)
                .is_some_and(|t| t.runs.iter().any(|&(a, b)| (a..=b).contains(&c)))
        };
        // The keycap bases and U+2764 have variation sequences; U+1F468 has
        // none.
        for c in [0x23, 0x2A, 0x30, 0x39, 0x2764, 0x1F3F3] {
            assert!(has("VARIATION_BASES", c), "{c:X}");
        }
        assert!(!has("VARIATION_BASES", 0x1F468));
        // The skin tones are no pictographs; U+2642 and U+1F9B0 are.
        assert!(has("EXTENDED_PICTOGRAPHIC", 0x2642));
        assert!(has("EXTENDED_PICTOGRAPHIC", 0x1F9B0));
        assert!(!has("EXTENDED_PICTOGRAPHIC", 0x1F3FB));
        assert!(!has("EXTENDED_PICTOGRAPHIC", 0x31));
        // Devanagari's virama; Persian's yeh and khah join on both sides,
        // alef on its right; a fatha and a soft hyphen are transparent, the
        // non-joiner and the joiner are not.
        assert!(has("VIRAMA", 0x94D));
        // The escape, a C1 control, the separators, and an annotation
        // character are never kept; a joiner is not among them.
        for c in [0x1B, 0x9B, 0x2028, 0x2029, 0xFFF9, 0xFFFB] {
            assert!(has("NEVER_KEPT", c), "{c:X}");
        }
        assert!(!has("NEVER_KEPT", 0x200D));
        assert!(!has("NEVER_KEPT", 0xFFFC));
        for c in [0xAD, 0x200D, 0xFE0F, 0x3164, 0xE0001, 0xE0FFF] {
            assert!(has("DEFAULT_IGNORABLE", c), "{c:X}");
        }
        assert!(!has("DEFAULT_IGNORABLE", 0x20E3));
        assert!(has("EMOJI_MODIFIER", 0x1F3FB) && has("EMOJI_MODIFIER", 0x1F3FF));
        assert!(!has("EMOJI_MODIFIER", 0x1F3FA));
        // The keycaps of `#`, `*`, and the ten digits, and three flags of
        // tags after U+1F3F4: England, Scotland, and Wales.
        let keycaps: Vec<u32> = tables
            .iter()
            .find(|t| t.rust == "KEYCAP_BASES")
            .unwrap()
            .runs
            .iter()
            .flat_map(|&(a, b)| a..=b)
            .collect();
        let mut expected = vec![0x23, 0x2A];
        expected.extend(0x30..=0x39);
        assert_eq!(keycaps, expected);
        let flags = flags(&root).unwrap();
        assert_eq!(flags.base, 0x1F3F4);
        let england = vec![0xE0067, 0xE0062, 0xE0065, 0xE006E, 0xE0067, 0xE007F];
        assert_eq!(flags.tags.len(), 3);
        assert!(flags.tags.contains(&england));
        // Devanagari's ssa and Persian's yeh are letters; a vowel sign, a
        // digit, and the joiner are not.
        assert!(has("LETTER", 0x937));
        assert!(has("LETTER", 0x6CC));
        assert!(!has("LETTER", 0x93F));
        assert!(!has("LETTER", 0x31));
        assert!(!has("LETTER", 0x200D));
        assert!(has("JOINING_DUAL", 0x6CC));
        assert!(has("JOINING_DUAL", 0x62E));
        assert!(has("JOINING_RIGHT", 0x627));
        assert!(has("JOINING_TRANSPARENT", 0x64E));
        assert!(has("JOINING_TRANSPARENT", 0xAD));
        assert!(!has("JOINING_TRANSPARENT", 0x200C));
        assert!(!has("JOINING_TRANSPARENT", 0x200D));
    }
}
