//! What artidir-keys takes from a person or a caller, and how each is
//! written: a key's name, a host, a header's form and a caller's header,
//! a method, a path, who a call is for, and a key's own text. Whatever
//! reaches `curl` is checked here first, and refused rather than escaped
//! where it could change where the request goes.

use crate::limits::{HEADER_VALUE_MAX_BYTES, KEY_MAX_BYTES, PATH_MAX_BYTES, WHO_MAX_BYTES};

/// A key's name has the grammar of an outbox file's id
/// (`spec/format.md` §3.5), and a host is as a manifest's `network` writes
/// one (`spec/format.md` §4): both as the core reads them.
pub(crate) use artidir_base::grammar::{is_host, is_name};

/// The methods `send` takes.
pub const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];

pub fn is_method(method: &str) -> bool {
    METHODS.contains(&method)
}

/// A header's name: an HTTP token (RFC 9110 §5.6.2), at most 64 bytes.
pub fn is_header_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Headers that say how a request is framed or where it goes: no binding
/// puts its key in one, and none lets a caller set one.
const STEERING: [&str; 10] = [
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "te",
    "trailer",
    "expect",
    "forwarded",
];

/// Headers that change how an answer is encoded or cut, which would hide
/// a key the service echoed from the check for its text: no binding lets
/// a caller set one. `Accept`, which can ask for another form of the same
/// answer too, is the caller's own, a residual the keys
/// README states.
const SHAPING: [&str; 4] = ["accept-encoding", "accept-charset", "range", "if-range"];

/// The headers a caller always sets for itself.
pub const CALLER_ALWAYS: [&str; 2] = ["content-type", "accept"];

/// Why a header's name may not be a binding's own or one it lets a caller
/// set, if it may not.
pub fn refused_header(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if STEERING.contains(&lower.as_str())
        || lower.starts_with("proxy-")
        || lower.starts_with("x-forwarded-")
    {
        Some("it says how the request is framed or where it goes")
    } else if SHAPING.contains(&lower.as_str()) {
        Some("it changes how the answer is encoded or cut, which would hide a key echoed in it")
    } else if CALLER_ALWAYS.contains(&lower.as_str()) {
        Some("a caller always sets Content-Type and Accept itself")
    } else {
        None
    }
}

/// Text a header may hold: visible ASCII and the space.
fn is_header_text(text: &str) -> bool {
    text.bytes().all(|b| (0x20..0x7f).contains(&b))
}

/// The form a key is sent in: one header, with `{}` where the key goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderForm {
    pub name: String,
    /// What comes before the key in the header's value.
    pub prefix: String,
    /// What comes after it.
    pub suffix: String,
}

/// The form a binding takes when `add` names none.
pub const DEFAULT_FORM: &str = "Authorization: Bearer {}";

impl HeaderForm {
    /// `Name: prefix{}suffix`, as `add --header` takes it and the bindings
    /// file keeps it.
    pub fn parse(form: &str) -> Result<HeaderForm, String> {
        let Some((name, value)) = form.split_once(':') else {
            return Err("a header's form is `Name: value` with `{}` where the key goes".into());
        };
        if !is_header_name(name) {
            return Err(format!(
                "`{}` is not a header's name",
                crate::text::shown(name, 80)
            ));
        }
        if let Some(why) = refused_header(name) {
            return Err(format!("the key cannot be sent in {name}: {why}"));
        }
        let value = value.trim_start_matches(' ');
        if !is_header_text(value) || value.len() > HEADER_VALUE_MAX_BYTES {
            return Err(format!(
                "a header's form holds visible ASCII and spaces only, at most {HEADER_VALUE_MAX_BYTES} bytes"
            ));
        }
        if value.ends_with(' ') {
            return Err("a header's form does not end with a space".into());
        }
        let Some((prefix, suffix)) = value.split_once("{}") else {
            return Err("a header's form holds `{}` where the key goes".into());
        };
        if prefix.contains(['{', '}']) || suffix.contains(['{', '}']) {
            return Err("a header's form holds `{}` once, and no other brace".into());
        }
        Ok(HeaderForm {
            name: name.to_owned(),
            prefix: prefix.to_owned(),
            suffix: suffix.to_owned(),
        })
    }

    /// As the bindings file keeps it and `list` shows it.
    pub fn text(&self) -> String {
        format!("{}: {}{{}}{}", self.name, self.prefix, self.suffix)
    }
}

/// A header a caller sets: `Name: value`.
pub fn caller_header(header: &str) -> Result<(String, String), String> {
    let Some((name, value)) = header.split_once(':') else {
        return Err("a header is `Name: value`".into());
    };
    if !is_header_name(name) {
        return Err(format!(
            "`{}` is not a header's name",
            crate::text::shown(name, 80)
        ));
    }
    let value = value.trim_matches(' ');
    if !is_header_text(value) || value.len() > HEADER_VALUE_MAX_BYTES {
        return Err(format!(
            "the value of {name} holds visible ASCII and spaces only, at most {HEADER_VALUE_MAX_BYTES} bytes"
        ));
    }
    Ok((name.to_owned(), value.to_owned()))
}

/// A path `send` takes, query included: it begins with one `/`, holds only
/// what a URI's path and query may hold (RFC 3986: letters, digits,
/// `-._~!$&'()*+,;=:@/?`, and `%` with two hex digits), no fragment, no
/// backslash, no space or line break, and no segment that is `.` or `..`
/// however it is written. So `curl`, which sends it as it is, sends it to
/// the bound host and nowhere else, and the log records what was sent.
/// Gives the path without its query.
pub fn path(path: &str) -> Result<&str, String> {
    let bytes = path.as_bytes();
    if bytes.first() != Some(&b'/') {
        return Err("a path begins with `/`".into());
    }
    if bytes.get(1) == Some(&b'/') {
        return Err("a path does not begin with `//`".into());
    }
    if bytes.len() > PATH_MAX_BYTES {
        return Err(format!("a path is at most {PATH_MAX_BYTES} bytes"));
    }
    let mut n = 0;
    while n < bytes.len() {
        let b = bytes[n];
        if b == b'%' {
            let hex = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_hexdigit);
            if !(hex(n + 1) && hex(n + 2)) {
                return Err("a `%` in a path is followed by two hex digits".into());
            }
            n += 3;
            continue;
        }
        if !(b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/?".contains(&b)) {
            return Err(match b {
                b'#' => "a path holds no fragment (`#`)".into(),
                b'\\' => "a path holds no backslash".into(),
                b'\r' | b'\n' => "a path holds no line break".into(),
                _ if b >= 0x80 => {
                    "a path holds ASCII only: write other characters as `%` and hex".into()
                }
                _ => format!(
                    "a path holds no `{}`: write it as `%` and hex",
                    crate::text::shown(&char::from(b).to_string(), 4)
                ),
            });
        }
        n += 1;
    }
    let bare = path.split_once('?').map_or(path, |(p, _)| p);
    for segment in bare.split('/') {
        let decoded = segment.replace("%2e", ".").replace("%2E", ".");
        if decoded == "." || decoded == ".." {
            return Err("a path holds no `.` or `..` segment".into());
        }
    }
    Ok(bare)
}

/// Who a call is for, as declared: text of at most `WHO_MAX_BYTES` bytes
/// with no control character.
pub fn is_who(who: &str) -> bool {
    !who.is_empty() && who.len() <= WHO_MAX_BYTES && !who.chars().any(char::is_control)
}

/// A key's own text: visible ASCII with no space, at most `KEY_MAX_BYTES`
/// bytes. It goes into a header's value as it is.
pub fn is_key(key: &[u8]) -> bool {
    (1..=KEY_MAX_BYTES).contains(&key.len()) && key.iter().all(|b| (0x21..0x7f).contains(b))
}
