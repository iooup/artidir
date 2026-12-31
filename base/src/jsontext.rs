//! Exact JSON text (`spec/refs-and-storage.md` §5.4, `spec/bridge.md` §4):
//! re-indent a value changing only whitespace; find the text of the value
//! a JSON Pointer (RFC 6901) names; and find where each member of an
//! object and each item of an array lies, to change, add, or remove one
//! and keep every other byte, as `artidir-run` keeps an agent's card true
//! (`run/README.md`). Pure. Key order, number literals, and string escapes stay
//! as written; the text is never decoded into a map and encoded again.
//!
//! Every function takes text a JSON parser has already accepted, and one
//! scanner reads it. Those that find members and items say where the text
//! is not what they were asked to read, so what an edit made can be
//! checked.
//!
//! [`Members`] is the one parse that reads an object as a manifest is
//! read: its members in order, a name written twice refused; and
//! [`pointer_to`] spells the JSON Pointer to one of them.

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::fmt;
use std::ops::Range;

/// Re-indents a JSON value with two spaces per level and ends it with one
/// newline. Empty objects and arrays stay `{}` and `[]`.
pub fn reindent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut depth = 0usize;
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    };
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        match byte {
            b'"' => {
                let end = string_end(bytes, i);
                out.push_str(text.get(i..end).unwrap_or_default());
                i = end;
            }
            b'{' | b'[' => {
                let close = if byte == b'{' { b'}' } else { b']' };
                let next = skip_space(bytes, i + 1);
                if bytes.get(next) == Some(&close) {
                    out.push(char::from(byte));
                    out.push(char::from(close));
                    i = next + 1;
                } else {
                    out.push(char::from(byte));
                    depth += 1;
                    newline(&mut out, depth);
                    i += 1;
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(char::from(byte));
                i += 1;
            }
            b',' => {
                out.push(',');
                newline(&mut out, depth);
                i += 1;
            }
            b':' => {
                out.push_str(": ");
                i += 1;
            }
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            _ => {
                let end = scalar_end(bytes, i);
                out.push_str(text.get(i..end).unwrap_or_default());
                i = end;
            }
        }
    }
    out.push('\n');
    out
}

/// Why a pointer names nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerError {
    /// Not a JSON Pointer: it neither is empty nor starts with `/`, or an
    /// escape is not `~0` or `~1`.
    Invalid,
    /// A member or index the value does not have.
    Missing,
}

/// The text of the value `pointer` names inside `text`, without the
/// whitespace around it.
pub fn pointer<'t>(text: &'t str, pointer: &str) -> Result<&'t str, PointerError> {
    let bytes = text.as_bytes();
    let mut start = skip_space(bytes, 0);
    if !pointer.is_empty() {
        let rest = pointer.strip_prefix('/').ok_or(PointerError::Invalid)?;
        for token in rest.split('/') {
            let token = unescape(token)?;
            start = child(text, start, &token)?;
        }
    }
    let end = value_end(bytes, start);
    text.get(start..end).ok_or(PointerError::Missing)
}

/// The text of a JSON object with its top-level member `key` set to the
/// JSON text `value`: replaced where it stands, or added last. None when
/// the text is not an object.
pub fn set_member(text: &str, key: &str, value: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let open = skip_space(bytes, 0);
    if bytes.get(open) != Some(&b'{') {
        return None;
    }
    let key_text = serde_json::to_string(key).ok()?;
    let mut i = skip_space(bytes, open + 1);
    let mut last_end = None;
    while bytes.get(i) == Some(&b'"') {
        let key_end = string_end(bytes, i);
        let name: String = serde_json::from_str(text.get(i..key_end)?).ok()?;
        let start = skip_space(bytes, skip_space(bytes, key_end) + 1);
        let end = value_end(bytes, start);
        if name == key {
            return Some(format!("{}{value}{}", text.get(..start)?, text.get(end..)?));
        }
        last_end = Some(end);
        let after = skip_space(bytes, end);
        if bytes.get(after) != Some(&b',') {
            break;
        }
        i = skip_space(bytes, after + 1);
    }
    Some(match last_end {
        Some(end) => format!(
            "{}, {key_text}: {value}{}",
            text.get(..end)?,
            text.get(end..)?
        ),
        None => format!(
            "{}{key_text}: {value}{}",
            text.get(..=open)?,
            text.get(open + 1..)?
        ),
    })
}

/// Where a text is not what a function was asked to read: the byte at
/// which it found something else.
#[derive(Debug, PartialEq, Eq)]
pub struct Malformed(pub usize);

/// One member of an object: its key, decoded, where the key's quoted text
/// lies, and where its value lies.
#[derive(Debug, Clone)]
pub struct MemberAt {
    pub name: String,
    pub key: Range<usize>,
    pub value: Range<usize>,
}

/// The members of the object that opens at `at`, and where it ends.
pub fn members_of(text: &[u8], at: usize) -> Result<(Vec<MemberAt>, usize), Malformed> {
    if text.get(at) != Some(&b'{') {
        return Err(Malformed(at));
    }
    let mut members = Vec::new();
    let mut i = skip_space(text, at + 1);
    if text.get(i) == Some(&b'}') {
        return Ok((members, i + 1));
    }
    loop {
        if text.get(i) != Some(&b'"') {
            return Err(Malformed(i));
        }
        let key_end = string_end(text, i);
        let name = text
            .get(i..key_end)
            .and_then(|key| serde_json::from_slice::<String>(key).ok())
            .ok_or(Malformed(i))?;
        let colon = skip_space(text, key_end);
        if text.get(colon) != Some(&b':') {
            return Err(Malformed(colon));
        }
        let start = skip_space(text, colon + 1);
        let end = present_value_end(text, start)?;
        members.push(MemberAt {
            name,
            key: i..key_end,
            value: start..end,
        });
        let next = skip_space(text, end);
        match text.get(next) {
            Some(b',') => i = skip_space(text, next + 1),
            Some(b'}') => return Ok((members, next + 1)),
            _ => return Err(Malformed(next)),
        }
    }
}

/// The items of the array that opens at `at`, and where it ends.
pub fn items_of(text: &[u8], at: usize) -> Result<(Vec<Range<usize>>, usize), Malformed> {
    if text.get(at) != Some(&b'[') {
        return Err(Malformed(at));
    }
    let mut items = Vec::new();
    let mut i = skip_space(text, at + 1);
    if text.get(i) == Some(&b']') {
        return Ok((items, i + 1));
    }
    loop {
        let end = present_value_end(text, i)?;
        items.push(i..end);
        let next = skip_space(text, end);
        match text.get(next) {
            Some(b',') => i = skip_space(text, next + 1),
            Some(b']') => return Ok((items, next + 1)),
            _ => return Err(Malformed(next)),
        }
    }
}

/// The end of the value that starts at `at`, which must be there.
fn present_value_end(text: &[u8], at: usize) -> Result<usize, Malformed> {
    match text.get(at) {
        None | Some(b',' | b':' | b']' | b'}') => Err(Malformed(at)),
        Some(_) => Ok(value_end(text, at)),
    }
}

/// The text with the member `index` of the object at `object` removed,
/// with the comma that joined it and nothing else.
pub fn without_member(text: &str, object: usize, index: usize) -> Result<String, Malformed> {
    let (members, _) = members_of(text.as_bytes(), object)?;
    let cut = match (members.len(), index) {
        (0, _) => return Err(Malformed(object)),
        (_, i) if i >= members.len() => return Err(Malformed(object)),
        // The only member: the object keeps its braces and what was
        // between the last value and the closing brace.
        (1, _) => members[0].key.start..members[0].value.end,
        (n, i) if i + 1 < n => members[i].key.start..members[i + 1].key.start,
        (_, i) => members[i - 1].value.end..members[i].value.end,
    };
    Ok(format!("{}{}", &text[..cut.start], &text[cut.end..]))
}

/// The text with the value of member `index` of the object at `object`
/// replaced by `value`, a JSON text.
pub fn with_value(
    text: &str,
    object: usize,
    index: usize,
    value: &str,
) -> Result<String, Malformed> {
    let (members, _) = members_of(text.as_bytes(), object)?;
    let at = members.get(index).ok_or(Malformed(object))?.value.clone();
    Ok(format!("{}{}{}", &text[..at.start], value, &text[at.end..]))
}

/// The text with a member `"name": value` added after the last member of
/// the object at `object`, set out as its first member is: the same space
/// before the key, and the same between the key and the value.
pub fn with_member(
    text: &str,
    object: usize,
    name: &str,
    value: &str,
) -> Result<String, Malformed> {
    let (members, _) = members_of(text.as_bytes(), object)?;
    let key = serde_json::to_string(name).map_err(|_| Malformed(object))?;
    let Some(first) = members.first() else {
        return Ok(format!(
            "{}{key}: {value}{}",
            &text[..=object],
            &text[object + 1..]
        ));
    };
    let indent = &text[object + 1..first.key.start];
    let colon = &text[first.key.end..first.value.start];
    let last = members.last().map_or(first.value.end, |m| m.value.end);
    Ok(format!(
        "{},{indent}{key}{colon}{value}{}",
        &text[..last],
        &text[last..]
    ))
}

/// `~1` is `/` and `~0` is `~`; any other `~` is invalid.
fn unescape(token: &str) -> Result<String, PointerError> {
    let mut out = String::with_capacity(token.len());
    let mut chars = token.chars();
    while let Some(c) = chars.next() {
        if c == '~' {
            match chars.next() {
                Some('0') => out.push('~'),
                Some('1') => out.push('/'),
                _ => return Err(PointerError::Invalid),
            }
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

/// The start of the member `token` of the object, or of the element at
/// index `token` of the array, that starts at `at`.
fn child(text: &str, at: usize, token: &str) -> Result<usize, PointerError> {
    let bytes = text.as_bytes();
    match bytes.get(at) {
        Some(b'{') => {
            let mut i = skip_space(bytes, at + 1);
            while bytes.get(i) == Some(&b'"') {
                let key_end = string_end(bytes, i);
                let key: String = text
                    .get(i..key_end)
                    .and_then(|k| serde_json::from_str(k).ok())
                    .ok_or(PointerError::Missing)?;
                let colon = skip_space(bytes, key_end);
                let value = skip_space(bytes, colon + 1);
                if key == token {
                    return Ok(value);
                }
                let after = skip_space(bytes, value_end(bytes, value));
                if bytes.get(after) != Some(&b',') {
                    break;
                }
                i = skip_space(bytes, after + 1);
            }
            Err(PointerError::Missing)
        }
        Some(b'[') => {
            let valid = !token.is_empty()
                && token.bytes().all(|b| b.is_ascii_digit())
                && (token == "0" || !token.starts_with('0'));
            let index: usize = if valid {
                token.parse().map_err(|_| PointerError::Missing)?
            } else {
                return Err(PointerError::Missing);
            };
            let mut i = skip_space(bytes, at + 1);
            if bytes.get(i) == Some(&b']') {
                return Err(PointerError::Missing);
            }
            for _ in 0..index {
                let after = skip_space(bytes, value_end(bytes, i));
                if bytes.get(after) != Some(&b',') {
                    return Err(PointerError::Missing);
                }
                i = skip_space(bytes, after + 1);
            }
            Ok(i)
        }
        _ => Err(PointerError::Missing),
    }
}

fn skip_space(bytes: &[u8], mut i: usize) -> usize {
    while matches!(bytes.get(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        i += 1;
    }
    i
}

/// The index just past the string that starts at `start` (a quote).
fn string_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while let Some(&byte) = bytes.get(i) {
        match byte {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// The index just past a number or literal that starts at `start`.
fn scalar_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while let Some(&byte) = bytes.get(i) {
        if matches!(
            byte,
            b' ' | b'\t' | b'\n' | b'\r' | b',' | b':' | b']' | b'}'
        ) {
            break;
        }
        i += 1;
    }
    i
}

/// The index just past the value that starts at `start`.
fn value_end(bytes: &[u8], start: usize) -> usize {
    match bytes.get(start) {
        Some(b'"') => string_end(bytes, start),
        Some(b'{' | b'[') => {
            let mut depth = 0usize;
            let mut i = start;
            while let Some(&byte) = bytes.get(i) {
                match byte {
                    b'"' => {
                        i = string_end(bytes, i);
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            return i + 1;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            bytes.len()
        }
        _ => scalar_end(bytes, start),
    }
}

/// A JSON Pointer (RFC 6901) to the member at `path`.
pub fn pointer_to(path: &[&str]) -> String {
    path.iter()
        .map(|part| format!("/{}", part.replace('~', "~0").replace('/', "~1")))
        .collect()
}

/// An object's members in document order, or none for any other JSON
/// value. A name that appears twice fails the parse: readers disagree on
/// which value wins, so such a manifest is not trustworthy.
pub struct Members(pub Option<Vec<(String, Box<RawValue>)>>);

impl<'de> Deserialize<'de> for Members {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Members, D::Error> {
        struct MembersVisitor;

        impl<'de> Visitor<'de> for MembersVisitor {
            type Value = Members;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON value")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Members, A::Error> {
                let mut members: Vec<(String, Box<RawValue>)> = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, Box<RawValue>>()? {
                    if members.iter().any(|(k, _)| k == &key) {
                        return Err(serde::de::Error::custom("a member name appears twice"));
                    }
                    members.push((key, value));
                }
                Ok(Members(Some(members)))
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Members, A::Error> {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(Members(None))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Members, E> {
                Ok(Members(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Members, E> {
                Ok(Members(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Members, E> {
                Ok(Members(None))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Members, E> {
                Ok(Members(None))
            }
            fn visit_str<E>(self, _: &str) -> Result<Members, E> {
                Ok(Members(None))
            }
            fn visit_unit<E>(self) -> Result<Members, E> {
                Ok(Members(None))
            }
        }

        deserializer.deserialize_any(MembersVisitor)
    }
}

#[cfg(test)]
mod tests;
