//! The request as `curl` takes it, and the answer as it gives it back.
//!
//! `curl` is started as `curl -q --config /dev/fd/<n>`: `-q` first, so it
//! reads no configuration file of its own (`man curl`: it must be the
//! first argument), and everything else from a pipe on a descriptor of its
//! own, `<n>`. A body is its standard input, which `curl` reads whole where
//! the configuration says `data-binary = "@-"`. So the key is never on a
//! command line, what the caller gave is never one of `curl`'s arguments,
//! and no line of the configuration is longer than a header, whatever the
//! body's size.
//!
//! The configuration pins the request: the bound host over HTTPS alone, no
//! proxy, no redirect, no URL globbing, the path sent as it is, the bounds
//! of `spec/limits.md`, and the caller's bytes as they are. It is all in
//! its pipe, and the body all where `curl` reads it, before `curl` starts
//! (`process::Filled`): a `curl` that starts has the whole request, and a
//! program stopped before has started none. The key's line still comes
//! after those that name where the request goes, the URL, its protocols,
//! and the redirects it may follow.

use crate::grammar::HeaderForm;
use crate::limits::{KEYS_RESPONSE_MAX_BYTES, KEYS_SEND_MAX_SECONDS};
use crate::secret::Secret;

/// `curl`'s arguments: these, then the path of its configuration's pipe.
pub const ARGS: [&str; 2] = ["-q", "--config"];

/// The one variable `curl` is started with; nothing of the caller's
/// environment reaches it.
pub const ENV: [(&str, &str); 1] = [("PATH", "/usr/bin:/bin")];

/// One request.
pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub form: &'a HeaderForm,
    pub key: &'a Secret,
    /// The headers the caller set, each checked: never the bound one.
    pub headers: &'a [(String, String)],
    /// Whether the caller gave a body; the body itself goes on standard
    /// input.
    pub has_body: bool,
}

/// Where the request goes: `https://<host>` in every build but a test's,
/// which may send it to a loopback address of its own over HTTP.
pub struct Origin {
    pub url: String,
    pub proto: &'static str,
}

impl Origin {
    pub fn https(host: &str) -> Origin {
        Origin {
            url: format!("https://{host}"),
            proto: "=https",
        }
    }
}

/// `bytes` within double quotes, as `curl` reads a configuration's value
/// (`man curl`, `--config`): `\\`, `\"`, `\t`, `\n`, `\r`, and `\v` are
/// escapes, and every other byte stands for itself. A zero byte cannot be
/// written, and none reaches here.
fn quote(out: &mut Secret, bytes: &[u8]) {
    out.extend(b"\"");
    let mut run = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let escape: &[u8] = match b {
            b'\\' => b"\\\\",
            b'"' => b"\\\"",
            b'\t' => b"\\t",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            0x0b => b"\\v",
            _ => continue,
        };
        out.extend(&bytes[run..i]);
        out.extend(escape);
        run = i + 1;
    }
    out.extend(&bytes[run..]);
    out.extend(b"\"\n");
}

fn line(out: &mut Secret, option: &str, value: &[u8]) {
    out.extend(option.as_bytes());
    out.extend(b" = ");
    quote(out, value);
}

/// The configuration `curl` reads from its pipe: it holds the key, in
/// the bound header alone.
pub fn config(request: &Request<'_>, origin: &Origin, boundary: &str) -> Secret {
    let mut out = Secret::with_capacity(
        2 * (request.key.len() + request.path.len() + request.headers.len() * 1100) + 4096,
    );
    line(
        &mut out,
        "url",
        format!("{}{}", origin.url, request.path).as_bytes(),
    );
    line(&mut out, "proxy", b"");
    line(&mut out, "request", request.method.as_bytes());
    line(&mut out, "proto", origin.proto.as_bytes());
    line(&mut out, "proto-redir", origin.proto.as_bytes());
    line(&mut out, "max-redirs", b"0");
    line(
        &mut out,
        "max-time",
        KEYS_SEND_MAX_SECONDS.to_string().as_bytes(),
    );
    line(
        &mut out,
        "max-filesize",
        KEYS_RESPONSE_MAX_BYTES.to_string().as_bytes(),
    );
    out.extend(b"globoff\npath-as-is\nsilent\nshow-error\n");
    line(
        &mut out,
        "user-agent",
        concat!("artidir-keys/", env!("CARGO_PKG_VERSION")).as_bytes(),
    );
    line(
        &mut out,
        "write-out",
        format!("{boundary}%{{http_code}} %{{content_type}}").as_bytes(),
    );
    let mut header = Secret::with_capacity(
        request.form.name.len()
            + request.form.prefix.len()
            + request.key.len()
            + request.form.suffix.len()
            + 2,
    );
    header.extend(request.form.name.as_bytes());
    header.extend(b": ");
    header.extend(request.form.prefix.as_bytes());
    header.extend(request.key.as_bytes());
    header.extend(request.form.suffix.as_bytes());
    line(&mut out, "header", header.as_bytes());
    drop(header);
    let mut typed = false;
    for (name, value) in request.headers {
        typed |= name.eq_ignore_ascii_case("content-type");
        line(&mut out, "header", format!("{name}: {value}").as_bytes());
    }
    let body = request.has_body || matches!(request.method, "POST" | "PUT" | "PATCH");
    if body {
        if !typed {
            // `--data-binary` would name a form's type the caller did not.
            line(&mut out, "header", b"Content-Type:");
        }
        line(&mut out, "data-binary", b"@-");
    }
    out
}

/// An answer: its status, and where its content type is and its body ends
/// in what `curl` wrote. Neither is copied out of it, since either may
/// hold the key's text until it is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    /// Empty when there is none, or it is not at most 256 printable ASCII
    /// characters.
    pub content_type: std::ops::Range<usize>,
    pub body_len: usize,
}

/// The answer in what `curl` wrote: the body, then `boundary`, the status,
/// a space, and the content type. `None` when `curl` wrote no answer.
pub fn answer(out: &[u8], boundary: &str) -> Option<Answer> {
    let b = boundary.as_bytes();
    let at = out.windows(b.len()).rposition(|w| w == b)?;
    let trailer = std::str::from_utf8(&out[at + b.len()..]).ok()?;
    let (status, given) = trailer.split_once(' ').unwrap_or((trailer, ""));
    let status: u16 = status.parse().ok().filter(|s| (100..=999).contains(s))?;
    let content_type = if given.len() <= 256 && given.bytes().all(|c| (0x20..0x7f).contains(&c)) {
        let from = out.len() - given.trim_start().len();
        from..from + given.trim().len()
    } else {
        out.len()..out.len()
    };
    Some(Answer {
        status,
        content_type,
        body_len: at,
    })
}

/// What `curl`'s exit code says, in words.
pub fn failure(code: i32) -> (&'static str, &'static str) {
    match code {
        6 => ("unreachable", "the bound host's name could not be resolved"),
        7 => ("unreachable", "the bound host could not be reached"),
        28 => (
            "timed_out",
            "the request took longer than KeysSendMaxSeconds",
        ),
        // Each before a request is made; 80, a TLS shutdown that failed,
        // comes after one, and is a failure of curl's own.
        35 | 51 | 53 | 54 | 58 | 59 | 60 | 64 | 66 | 77 | 82 | 83 | 90 | 91 => (
            "tls_failed",
            "the bound host's TLS connection or certificate was refused",
        ),
        63 => (
            "too_large",
            "the answer is larger than KeysResponseMaxBytes",
        ),
        1 => ("curl_failed", "curl refused HTTPS: it was built without it"),
        _ => ("curl_failed", "curl failed"),
    }
}
