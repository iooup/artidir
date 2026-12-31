//! Text a person reads: what a tool, `curl`, or a file said is shown with
//! the characters the rule that shows text writes out written as escapes,
//! cut to a bound, so it cannot drive the terminal or forge a line. The
//! rule and the escape are `base/text`'s, the one the core and the
//! companions use (decision 56).

use artidir_base::text::{clip, escaped};

/// `text` cut to at most `max` characters, the `…` that marks a cut among
/// them, with each character that moves or hides text written as an
/// escape. It is cut before it is escaped, so no escape is cut in half.
pub fn shown(text: &str, max: usize) -> String {
    escaped(&clip(text, max))
}

/// The last line of what a program wrote on its error output that holds
/// something, shown.
pub fn last_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .map(|l| shown(l, 200))
        .unwrap_or_default()
}
