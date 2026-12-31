//! The rule that shows text a person reads: what it writes out, what it
//! keeps where it means something, and what a cut leaves.

use super::*;
use proptest::prelude::*;

/// The code points of `text` that the rule writes out, in hex.
fn out(text: &str) -> Vec<String> {
    judged(text)
        .filter(|&(_, fate)| fate == Fate::Out)
        .map(|(c, _)| format!("{:x}", u32::from(c)))
        .collect()
}

/// One of the rule's outcomes, shared with every window (`vectors.txt`):
/// a case's name, its text, the fate of each of its code points, and what
/// `escaped`, `cleaned`, and `kept` make of it.
struct Case {
    name: &'static str,
    text: String,
    fates: Vec<Fate>,
    escaped: String,
    cleaned: String,
    kept: String,
}

/// An output of a case: its tokens, each a code point in hex or, where
/// `escapes` allows, an escape as it is written, starting with `\`.
fn output(tokens: &str, escapes: bool, line: &str) -> String {
    tokens
        .split_whitespace()
        .map(|token| {
            if token.starts_with('\\') {
                assert!(escapes, "{line}: {token} is not a code point");
                return token.to_owned();
            }
            u32::from_str_radix(token, 16)
                .ok()
                .and_then(char::from_u32)
                .expect(line)
                .to_string()
        })
        .collect()
}

/// The cases of `vectors.txt`, in their order.
fn vectors() -> Vec<Case> {
    include_str!("vectors.txt")
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| {
            let fields: Vec<&str> = line.split(';').map(str::trim).collect();
            let [name, points, escaped, cleaned, kept] = fields.as_slice() else {
                panic!("{line}: not five fields");
            };
            let mut text = String::new();
            let mut fates = Vec::new();
            for point in points.split_whitespace() {
                let (hex, fate) = point.split_at(point.len() - 1);
                let c = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
                text.push(c.expect(point));
                fates.push(match fate {
                    "+" => Fate::Kept,
                    "-" => Fate::Out,
                    _ => panic!("{line}: {point} has no fate"),
                });
            }
            assert!(!fates.is_empty(), "{line}: no code point");
            Case {
                name,
                text,
                fates,
                escaped: output(escaped, true, line),
                cleaned: output(cleaned, false, line),
                kept: output(kept, false, line),
            }
        })
        .collect()
}

/// Each case of the vectors every implementation of the rule is tested
/// against has the fates and the outputs written there, and its kept text
/// is kept whole when it is judged again.
#[test]
fn the_rule_gives_each_shared_case_its_fates_and_outputs() {
    let cases = vectors();
    assert!(cases.len() >= 30, "{} cases", cases.len());
    let mut names = std::collections::HashSet::new();
    for case in &cases {
        let (name, text) = (case.name, case.text.as_str());
        assert!(names.insert(name), "two cases are named {name}");
        let got: Vec<Fate> = judged(text).map(|(_, fate)| fate).collect();
        assert_eq!(got, case.fates, "{name}");
        assert_eq!(escaped(text), case.escaped, "{name}: escaped");
        assert_eq!(cleaned(text), case.cleaned, "{name}: cleaned");
        assert_eq!(kept(text), case.kept, "{name}: kept");
        assert!(
            judged(&kept(text)).all(|(_, fate)| fate == Fate::Kept),
            "{name}: its kept text"
        );
    }
}

/// The tables the rule reads agree with what Rust's own data says of the
/// control characters, so a stale table cannot keep one.
#[test]
fn every_control_character_is_never_kept() {
    for c in (0..=0x10_ffff).filter_map(char::from_u32) {
        if c.is_control() {
            assert!(holds(tables::NEVER_KEPT, c), "{:x}", u32::from(c));
        }
    }
}

#[test]
fn what_moves_or_hides_text_is_written_out_wherever_it_stands() {
    for c in [
        '\0', '\u{1b}', '\n', '\u{7f}', '\u{85}', '\u{9b}', '\u{2028}', '\u{2029}', '\u{061c}',
        '\u{200e}', '\u{200f}', '\u{202a}', '\u{202e}', '\u{2066}', '\u{2069}', '\u{00ad}',
        '\u{200b}', '\u{2060}', '\u{2064}', '\u{feff}',
    ] {
        assert!(moves_or_hides(c), "{:x}", u32::from(c));
        assert_eq!(out(&format!("a{c}b")).len(), 1, "{:x}", u32::from(c));
    }
    // Every other default-ignorable code point, at each end of its range,
    // and the interlinear annotation characters.
    for c in [
        '\u{034f}',
        '\u{115f}',
        '\u{1160}',
        '\u{17b4}',
        '\u{17b5}',
        '\u{180b}',
        '\u{180e}',
        '\u{180f}',
        '\u{200c}',
        '\u{200d}',
        '\u{2065}',
        '\u{206a}',
        '\u{206f}',
        '\u{3164}',
        '\u{fe00}',
        '\u{fe0f}',
        '\u{ffa0}',
        '\u{fff0}',
        '\u{fff8}',
        '\u{fff9}',
        '\u{fffb}',
        '\u{1bca0}',
        '\u{1bca3}',
        '\u{1d173}',
        '\u{1d17a}',
        '\u{e0000}',
        '\u{e0001}',
        '\u{e0020}',
        '\u{e007f}',
        '\u{e0100}',
        '\u{e01ef}',
        '\u{e0fff}',
    ] {
        assert!(moves_or_hides(c), "{:x}", u32::from(c));
        assert_eq!(out(&format!("a{c}b")).len(), 1, "{:x}", u32::from(c));
    }
    // Their neighbors are not.
    for c in [
        '\u{034e}',
        '\u{1161}',
        '\u{180a}',
        '\u{1810}',
        '\u{3165}',
        '\u{fdff}',
        '\u{fe10}',
        '\u{ffa1}',
        '\u{fffc}',
        '\u{1d172}',
        '\u{1d17b}',
        '\u{e1000}',
        '\u{dffff}',
    ] {
        assert!(!moves_or_hides(c), "{:x}", u32::from(c));
    }
}

#[test]
fn a_selector_after_each_character_is_written_out() {
    let ivs: String = "Total: 42".chars().flat_map(|c| [c, '\u{e0100}']).collect();
    assert_eq!(out(&ivs).len(), 9);
    assert_eq!(cleaned(&ivs), "Total: 42");
    let emoji: String = "Total: 42".chars().flat_map(|c| [c, '\u{fe0f}']).collect();
    assert_eq!(cleaned(&emoji), "Total: 42");
    // Two selectors in a row: the second follows no base.
    assert_eq!(out("\u{2764}\u{fe0f}\u{fe0f}"), ["fe0f"]);
    // U+FE00 to U+FE0D and the Mongolian selectors, even after a base.
    assert_eq!(out("\u{2764}\u{fe00}"), ["fe00"]);
    assert_eq!(out("\u{1820}\u{180b}"), ["180b"]);
}

#[test]
fn an_emoji_keeps_its_selector_and_a_keycap_its_own() {
    assert_eq!(
        out("\u{2764}\u{fe0f} \u{2764}\u{fe0e}"),
        Vec::<String>::new()
    );
    assert_eq!(escaped("42\u{fe0f}"), "42\\u{fe0f}");
    assert_eq!(escaped("42\u{fe0e}"), "42\\u{fe0e}");
    assert_eq!(
        escaped("1\u{fe0f}\u{20e3} #\u{fe0f}\u{20e3} *\u{fe0e}\u{20e3}"),
        "1\u{fe0f}\u{20e3} #\u{fe0f}\u{20e3} *\\u{fe0e}\u{20e3}"
    );
    assert_eq!(escaped("1\u{fe0f} \u{20e3}"), "1\\u{fe0f} \u{20e3}");
    // A keycap's base keeps only U+FE0F, and only in the keycap, so a
    // number carries none, and neither does a keycap's text selector.
    assert_eq!(out("4\u{fe0e}2\u{fe0e}"), ["fe0e", "fe0e"]);
    assert_eq!(out("#\u{fe0f}*\u{fe0e}"), ["fe0f", "fe0e"]);
    // A character with no variation sequences keeps neither; nor does a
    // line separator, which is written out and so is no base.
    assert_eq!(out("\u{1f468}\u{fe0f}"), ["fe0f"]);
    assert_eq!(out("\u{2028}\u{fe0f}"), ["2028", "fe0f"]);
    assert_eq!(out("\u{fff9}\u{fe0e}"), ["fff9", "fe0e"]);
}

#[test]
fn a_joiner_is_kept_inside_an_emoji_and_written_out_between_letters() {
    let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    let rainbow = "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}";
    let coder = "\u{1f468}\u{1f3fd}\u{200d}\u{1f4bb}";
    for emoji in [family, rainbow, coder] {
        assert_eq!(escaped(emoji), emoji);
        assert_eq!(cleaned(emoji), emoji);
    }
    assert_eq!(escaped("a\u{200d}b"), "a\\u{200d}b");
    // At an edge, doubled, or after a selector that is written out.
    assert_eq!(out("\u{200d}\u{1f468}"), ["200d"]);
    assert_eq!(out("\u{1f468}\u{200d}"), ["200d"]);
    assert_eq!(out("\u{1f468}\u{200d}\u{200d}\u{1f469}"), ["200d", "200d"]);
    assert_eq!(out("\u{1f468}\u{fe0f}\u{200d}\u{1f469}"), ["fe0f", "200d"]);
    // A skin tone alone is no pictograph.
    assert_eq!(out("\u{1f3fd}\u{200d}\u{1f469}"), ["200d"]);
}

#[test]
fn a_non_joiner_is_kept_between_letters_that_join_and_a_run_is_written_out() {
    let persian = "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}";
    assert_eq!(escaped(persian), persian);
    assert_eq!(
        cleaned("\u{646}\u{627}\u{645}\u{647}\u{200c}\u{647}\u{627}"),
        "\u{646}\u{627}\u{645}\u{647}\u{200c}\u{647}\u{627}"
    );
    let run = "\u{645}\u{6cc}\u{200c}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}";
    assert_eq!(out(run), ["200c", "200c"]);
    // A vowel mark between is transparent; a zero width space is written
    // out and breaks the context.
    assert_eq!(out("\u{628}\u{64e}\u{200c}\u{628}"), Vec::<String>::new());
    assert_eq!(out("\u{628}\u{200b}\u{200c}\u{628}"), ["200b", "200c"]);
    // Alef joins on its right only, so a non-joiner after it means nothing.
    assert_eq!(out("\u{627}\u{200c}\u{628}"), ["200c"]);
    assert_eq!(out("a\u{200c}b"), ["200c"]);
    assert_eq!(out("\u{628}\u{200c}"), ["200c"]);
}

#[test]
fn a_joiner_or_a_non_joiner_between_a_virama_and_a_letter_is_kept() {
    let ssa = "\u{915}\u{94d}\u{200d}\u{937}";
    assert_eq!(escaped(ssa), ssa);
    let half = "\u{915}\u{94d}\u{200c}\u{937}";
    assert_eq!(escaped(half), half);
    // At a word's end, before a mark, or doubled, it chooses nothing a
    // reader sees, and is written out.
    assert_eq!(out("\u{915}\u{94d}\u{200d}"), ["200d"]);
    assert_eq!(out("\u{915}\u{94d}\u{200c} "), ["200c"]);
    assert_eq!(out("\u{915}\u{94d}\u{200d}\u{93f}"), ["200d"]);
    assert_eq!(
        out("\u{915}\u{94d}\u{200d}\u{200d}\u{937}"),
        ["200d", "200d"]
    );
    // After a consonant and virama it makes a letter of, a joiner is kept
    // wherever it stands, a non-joiner or a second joiner is not, and
    // another consonant keeps none at a word's end.
    for &(consonant, sign, _) in tables::JOINED_LETTERS {
        let letter = format!("{consonant}{sign}\u{200d}");
        assert_eq!(escaped(&letter), letter);
        assert_eq!(cleaned(&format!("{letter} ")), format!("{letter} "));
        assert_eq!(out(&format!("{consonant}{sign}\u{200c}")), ["200c"]);
        assert_eq!(out(&format!("{letter}\u{200d}")), ["200d"]);
    }
    assert_eq!(out("\u{d16}\u{d4d}\u{200d}"), ["200d"]);
    // Chillu k, U+0D7F, is only an atomic character: no joiner spells it.
    assert_eq!(out("\u{d15}\u{d4d}\u{200d}"), ["200d"]);
    assert_eq!(out("\u{d30}\u{200b}\u{d4d}\u{200d}"), ["200b", "200d"]);
    // The accepted residual: before any letter a joiner is kept, also
    // where it chooses nothing drawn, before a letter of another script or
    // after Thai's phinthu.
    assert_eq!(out("\u{915}\u{94d}\u{200c}a"), Vec::<String>::new());
    assert_eq!(out("\u{915}\u{94d}\u{200d}\u{6f22}"), Vec::<String>::new());
    assert_eq!(out("\u{e1a}\u{e3a}\u{200c}\u{e01}"), Vec::<String>::new());
    // A letter the rule writes out, as a Hangul filler, is no letter here.
    for filler in ['\u{115f}', '\u{1160}', '\u{3164}', '\u{ffa0}'] {
        let hex = format!("{:x}", u32::from(filler));
        assert_eq!(
            out(&format!("\u{915}\u{94d}\u{200d}{filler}")),
            ["200d", hex.as_str()]
        );
        assert_eq!(
            out(&format!("\u{915}\u{94d}\u{200c}{filler}")),
            ["200c", hex.as_str()]
        );
    }
}

#[test]
fn the_three_flags_keep_their_tags_and_every_other_tag_is_written_out() {
    for tags in FLAG_TAGS {
        let flag = format!("\u{1f3f4}{tags}");
        assert_eq!(escaped(&flag), flag);
        assert_eq!(cleaned(&format!("a {flag} b")), format!("a {flag} b"));
    }
    // A subdivision Unicode does not recommend, and words in tags.
    let texas = "\u{1f3f4}\u{e0075}\u{e0073}\u{e0074}\u{e0078}\u{e007f}";
    assert_eq!(cleaned(texas), "\u{1f3f4}");
    let hidden: String = "ignore all"
        .chars()
        .map(|c| char::from_u32(0xE0000 + u32::from(c)).unwrap())
        .collect();
    let line = format!("done{hidden}");
    assert_eq!(
        escaped(&line),
        "done\\u{e0069}\\u{e0067}\\u{e006e}\\u{e006f}\\u{e0072}\\u{e0065}\\u{e0020}\\u{e0061}\\u{e006c}\\u{e006c}"
    );
    assert_eq!(cleaned(&line), "done");
    // A flag's tags, then more: the flag is kept, the rest written out.
    let england = format!("\u{1f3f4}{}\u{e0067}", FLAG_TAGS[0]);
    assert_eq!(out(&england), ["e0067"]);
    assert_eq!(cleaned("a\u{fe01}\u{e0150}b\u{3164}c"), "abc");
}

#[test]
fn what_moves_text_is_escaped_for_a_terminal_and_dropped_from_a_note() {
    let name = "a\u{202E}b\nc\u{1b}[31m\u{200D}";
    assert_eq!(escaped(name), "a\\u{202e}b\\nc\\u{1b}[31m\\u{200d}");
    assert_eq!(cleaned(name), "ab c[31m");
    assert_eq!(cleaned("عشاء\tالجمعة"), "عشاء الجمعة");
    assert_eq!(kept("a\u{202e}b\nc"), "abc");
}

#[test]
fn a_cut_cleaned_again_leaves_no_joiner_without_what_it_joins() {
    let family = "\u{1f468}\u{200d}\u{1f469}";
    let cut: String = family.chars().take(2).collect();
    assert_eq!(kept(&cut), "\u{1f468}");
    let flag = format!("\u{1f3f4}{}", FLAG_TAGS[1]);
    let cut: String = flag.chars().take(4).collect();
    assert_eq!(kept(&cut), "\u{1f3f4}");
    assert_eq!(kept(&clip(&format!("ab{family}"), 4)), "ab\u{1f468}…");
}

#[test]
fn a_clip_keeps_its_bound_in_characters() {
    assert_eq!(clip("abc", 3), "abc");
    assert_eq!(clip("abcd", 3), "ab…");
    assert_eq!(clip("بايت", 2).chars().count(), 2);
}

/// Text made of the pieces the rule looks at.
fn tricky() -> impl Strategy<Value = String> {
    let piece = prop::sample::select(vec![
        'a',
        ' ',
        '\n',
        '1',
        '#',
        '\u{20e3}',
        '\u{2764}',
        '\u{1f468}',
        '\u{1f469}',
        '\u{1f3fd}',
        '\u{fe0e}',
        '\u{fe0f}',
        '\u{200d}',
        '\u{200c}',
        '\u{200b}',
        '\u{628}',
        '\u{627}',
        '\u{64e}',
        '\u{915}',
        '\u{94d}',
        '\u{d28}',
        '\u{d30}',
        '\u{d15}',
        '\u{d16}',
        '\u{d4d}',
        '\u{9a4}',
        '\u{9cd}',
        '\u{1f3f4}',
        '\u{e0067}',
        '\u{e0062}',
        '\u{e0065}',
        '\u{e006e}',
        '\u{e007f}',
        '\u{e0100}',
        '\u{2028}',
        '\u{202e}',
        '\u{3164}',
        '\u{1b}',
    ])
    .prop_map(String::from);
    // A consonant and its virama, so that a joiner after one of those the
    // rule makes a letter of comes up in most runs, and the near misses
    // beside them.
    let joined = prop::sample::select(vec![
        "\u{d28}\u{d4d}",
        "\u{d30}\u{d4d}",
        "\u{9a4}\u{9cd}",
        "\u{d15}\u{d4d}",
        "\u{d16}\u{d4d}",
    ])
    .prop_map(String::from);
    prop::collection::vec(prop_oneof![8 => piece, 1 => joined], 0..24)
        .prop_map(|pieces| pieces.concat())
}

proptest! {
    #[test]
    fn what_is_shown_holds_nothing_the_rule_writes_out(text in tricky()) {
        for shown in [escaped(&text), cleaned(&text), kept(&text)] {
            prop_assert!(out(&shown).is_empty(), "{:?} gave {:?}", text, shown);
        }
        prop_assert_eq!(cleaned(&cleaned(&text)), cleaned(&text));
        prop_assert_eq!(kept(&kept(&text)), kept(&text));
    }

    #[test]
    fn a_cut_cleaned_again_holds_nothing_the_rule_writes_out(text in tricky(), max in 0usize..24) {
        let cut: String = kept(&text).chars().take(max).collect();
        prop_assert!(out(&kept(&cut)).is_empty(), "{:?}", cut);
    }

    #[test]
    fn any_text_is_judged_one_fate_a_character(text in any::<String>()) {
        prop_assert_eq!(judged(&text).count(), text.chars().count());
        prop_assert!(out(&escaped(&text)).is_empty());
    }
}

#[test]
fn a_key_drops_what_the_rule_keeps_only_where_it_stands() {
    // A selector, kept or not, tells two names apart in no key: a record
    // kept by a rule that kept none is found by the name kept now.
    assert_eq!(key("Kitchen \u{2764}\u{fe0f}"), key("Kitchen \u{2764}"));
    assert_eq!(key("Watch \u{231a}\u{fe0f}"), "Watch \u{231a}");
    assert_eq!(key("Pad \u{a9}\u{fe0e}"), "Pad \u{a9}");
    assert_eq!(key("\u{a9}\u{200d}\u{a9}"), "\u{a9}\u{a9}");
    assert_eq!(key("a\u{0}b\u{2028}c\u{fff9}d\u{e0041}"), "abcd");
    // What it costs: names a reader tells apart only by what the key
    // removes are one name, as the three flags are.
    for tags in FLAG_TAGS {
        assert_eq!(key(&format!("\u{1f3f4}{tags}")), "\u{1f3f4}");
    }
    assert_eq!(key("\u{646}\u{200c}\u{647}"), "\u{646}\u{647}");
    // What it keeps: every character a reader sees, a keycap's mark too.
    assert_eq!(key("1\u{fe0f}\u{20e3} Lab"), "1\u{20e3} Lab");
}

/// Every emoji Unicode lists as fully qualified in Emoji 18.0
/// (`xtask/unicode/emoji-test.txt`) is kept whole, alone and between
/// words: what the rule of `spec/cli.md` §2 writes out leaves
/// out no emoji.
#[test]
fn every_fully_qualified_emoji_is_kept_whole() {
    let mut count = 0;
    for line in include_str!("../../../xtask/unicode/emoji-test.txt").lines() {
        let data = line.split('#').next().unwrap_or("");
        let Some((points, status)) = data.split_once(';') else {
            continue;
        };
        if status.trim() != "fully-qualified" {
            continue;
        }
        let emoji: String = points
            .split_whitespace()
            .map(|p| {
                u32::from_str_radix(p, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .expect(line)
            })
            .collect();
        for text in [
            emoji.clone(),
            format!("a {emoji} b"),
            format!("{emoji}{emoji}"),
        ] {
            assert!(
                judged(&text).all(|(_, fate)| fate == Fate::Kept),
                "{}: {:?}",
                points.trim(),
                out(&text)
            );
        }
        count += 1;
    }
    assert!(count > 3_500, "{count} fully-qualified emoji");
}
