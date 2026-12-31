//! How text output — every report printed without `--json` — shows a name
//! or text a guest wrote (`spec/cli.md` §2): on its own line, with nothing
//! in it that a terminal acts on. What the rule that shows text writes out
//! — the one rule history and the MCP host also follow
//! (`report::judged`) — is written as escapes; everything else, Arabic and
//! emoji with the joiners and selectors that mean something included, as
//! it is. A backslash stays as it is, so an escape reads like the same
//! text typed: `--json` is the exact form.

use artidir_core::report::{Fate, ReportIssue, Summary, escaped, judged};
use std::borrow::Cow;
use std::fmt::Write as _;

/// `text` as text output shows it: `\n`, `\r`, and `\t` for those three,
/// `\u{…}` in lowercase hex for any other character the rule writes out.
pub fn shown(text: &str) -> Cow<'_, str> {
    if judged(text).all(|(_, fate)| fate == Fate::Kept) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(escaped(text))
}

/// An issue's line in a report: its severity, its code, where, and the
/// URL it names, when it says; the code, the place, and the URL, which is
/// page text, are shown as [`shown`] shows them.
pub fn issue_line(out: &mut String, issue: &ReportIssue) {
    let at = [issue.at.as_deref(), issue.url.as_deref()]
        .into_iter()
        .flatten()
        .fold(String::new(), |line, part| line + "  " + &shown(part));
    let _ = writeln!(out, "  {:<9}{}{at}", issue.severity, shown(&issue.code));
}

/// A report's last line: its errors, warnings, and advisories, counted.
pub fn summary_line(out: &mut String, summary: &Summary) {
    let s = summary;
    let _ = writeln!(
        out,
        "{} error{}, {} warning{}, {} advisor{}",
        s.errors,
        if s.errors == 1 { "" } else { "s" },
        s.warnings,
        if s.warnings == 1 { "" } else { "s" },
        s.advisories,
        if s.advisories == 1 { "y" } else { "ies" }
    );
}

#[cfg(test)]
mod tests {
    use super::{issue_line, shown, summary_line};
    use artidir_core::report::{ReportIssue, Summary};

    #[test]
    fn an_issue_and_a_summary_read_the_same_in_every_report() {
        let mut out = String::new();
        let issue = |code: &str, at: Option<&str>| ReportIssue {
            code: code.to_owned(),
            severity: "warning".to_owned(),
            at: at.map(str::to_owned),
            url: None,
            hint: None,
        };
        issue_line(&mut out, &issue("orphan_temp", Some("a\nb")));
        issue_line(&mut out, &issue("no_\u{1b}code", None));
        let named = ReportIssue {
            url: Some("https://cdn.example/\u{1b}[2J\u{202e}x.js\n".to_owned()),
            ..issue("external_code", None)
        };
        issue_line(&mut out, &named);
        for (errors, warnings, advisories) in [(1, 1, 1), (0, 2, 3)] {
            summary_line(
                &mut out,
                &Summary {
                    errors,
                    warnings,
                    advisories,
                },
            );
        }
        assert_eq!(
            out,
            "  warning  orphan_temp  a\\nb\n  warning  no_\\u{1b}code\n\
             \x20 warning  external_code  https://cdn.example/\\u{1b}[2J\\u{202e}x.js\\n\n\
             1 error, 1 warning, 1 advisory\n0 errors, 2 warnings, 3 advisories\n"
        );
    }

    #[test]
    fn plain_text_arabic_and_emoji_pass_as_they_are() {
        for text in [
            "apps/tasks/data",
            "مدن الملح",
            "👨\u{200d}👩\u{200d}👧 family",
            "نامه\u{200c}ها",
            "C:\\path \\n stays",
        ] {
            assert_eq!(shown(text), text, "{text}");
        }
    }

    #[test]
    fn a_joiner_or_a_selector_is_escaped_where_it_means_nothing() {
        assert_eq!(
            shown("a\u{200d}b \u{2764}\u{fe0f} 42\u{fe0f} 1\u{fe0f}\u{20e3}"),
            "a\\u{200d}b \u{2764}\u{fe0f} 42\\u{fe0f} 1\u{fe0f}\u{20e3}"
        );
        assert!(matches!(
            shown("\u{2764}\u{fe0f}"),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    #[test]
    fn nothing_a_terminal_acts_on_is_left() {
        assert_eq!(
            shown(".artidir-tmp-\u{1b}]0;pwned\u{7}\nsources:\n  evil"),
            ".artidir-tmp-\\u{1b}]0;pwned\\u{7}\\nsources:\\n  evil"
        );
        assert_eq!(shown("a\rb\tc"), "a\\rb\\tc");
        assert_eq!(
            shown("\u{9b}31m\u{85}\u{7f}\0"),
            "\\u{9b}31m\\u{85}\\u{7f}\\u{0}"
        );
        assert_eq!(
            shown("x\u{2028}y\u{2029}z"),
            "x\\u{2028}y\\u{2029}z",
            "line and paragraph separators"
        );
        assert_eq!(
            shown("abc\u{202e}fdp.exe\u{2066}\u{2069}\u{200f}\u{061c}"),
            "abc\\u{202e}fdp.exe\\u{2066}\\u{2069}\\u{200f}\\u{61c}",
            "bidirectional controls"
        );
        assert_eq!(
            shown("a\u{200b}b\u{2060}c\u{feff}d\u{ad}e\u{2062}f"),
            "a\\u{200b}b\\u{2060}c\\u{feff}d\\u{ad}e\\u{2062}f",
            "invisible characters"
        );
        // Every default-ignorable code point: words hidden in tags after a
        // visible one, selectors, the Hangul fillers, and the rest.
        assert_eq!(
            shown(
                "ok\u{e0072}\u{e006d}\u{fe01}\u{e0150}\u{3164}\u{115f}\u{ffa0}\u{180e}\u{34f}\u{206a}\u{fff9}\u{1d173}"
            ),
            "ok\\u{e0072}\\u{e006d}\\u{fe01}\\u{e0150}\\u{3164}\\u{115f}\\u{ffa0}\\u{180e}\\u{34f}\\u{206a}\\u{fff9}\\u{1d173}",
            "default-ignorable code points"
        );
    }
}
