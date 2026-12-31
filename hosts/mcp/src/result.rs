//! What a tool call answers (`spec/mcp.md` §3, §6): `structuredContent`
//! and a short text mirror within its limit, prefixed with the Ref it
//! concerns, or an error result whose mirror says why and what to do next.

use artidir_core::limits::as_usize;
use artidir_core::report::{Reader, Refusal, hint};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::BTreeMap;

/// A tool result: `structuredContent` and a short text mirror prefixed with
/// the Ref it concerns (`spec/mcp.md` §3, §6), or an error result carrying
/// `{ reason, … }` (`spec/bridge.md` §4).
pub(crate) fn result(
    provenance: &str,
    outcome: Result<Value, Value>,
    mirror: impl FnOnce(&Value) -> String,
) -> CallToolResult {
    match outcome {
        Ok(out) => {
            let text = within_limit(format!("{provenance}: {}", mirror(&out)));
            let mut done = CallToolResult::structured(out);
            done.content = vec![ContentBlock::text(text)];
            done
        }
        Err(data) => {
            let text = within_limit(format!("{provenance}: {}", refusal(&data)));
            let mut failed = CallToolResult::structured_error(data);
            failed.content = vec![ContentBlock::text(text)];
            failed
        }
    }
}

/// A text mirror within `MCPToolResultMaxBytes` (`spec/limits.md`): a longer
/// one is cut at a character boundary and ends with `…`, while
/// `structuredContent` keeps the whole value.
pub(crate) fn within_limit(mut text: String) -> String {
    const MORE: &str = "…";
    let max = as_usize::MCP_TOOL_RESULT_MAX_BYTES;
    if text.len() <= max {
        return text;
    }
    let end = text.floor_char_boundary(max.saturating_sub(MORE.len()));
    text.truncate(end);
    text.push_str(MORE);
    text
}

/// What a refusal's text mirror says (`spec/mcp.md` §3): its reason, why
/// when the core said, where and how a check refused a value, and the next
/// step where one helps.
fn refusal(data: &Value) -> String {
    said(Refusal::of(data), &place(data))
}

/// The `keyword` and `pointer` of a value a check refused, as `artidir`
/// writes them on its refusal's line, so a client that shows only text
/// learns where the data broke its schema and how; empty for any other
/// refusal.
fn place(data: &Value) -> String {
    let named: Vec<String> = ["keyword", "pointer"]
        .into_iter()
        .filter_map(|key| {
            let value = data.get(key)?.as_str()?;
            Some(format!("{key}={}", Value::from(value)))
        })
        .collect();
    if named.is_empty() {
        String::new()
    } else {
        format!(" ({})", named.join(", "))
    }
}

/// `refusal` of a refusal's `data` text, read without decoding the other
/// members, which may hold a value the SDK's maps cannot.
pub(crate) fn refusal_of(data: &RawValue) -> String {
    let members =
        serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(data.get()).unwrap_or_default();
    let said: serde_json::Map<String, Value> = ["reason", "detail", "cap", "keyword", "pointer"]
        .into_iter()
        .filter_map(|key| {
            let text = serde_json::from_str::<String>(members.get(key)?.get()).ok()?;
            Some((key.to_owned(), Value::String(text)))
        })
        .collect();
    refusal(&Value::Object(said))
}

/// The reason, why, where a check refused a value, and the next step from
/// the table `artidir` reads too (`spec/cli.md` §2.2), in the words of the
/// tools.
fn said(refusal: Refusal<'_>, place: &str) -> String {
    let mut text = match refusal.detail {
        Some(detail) => format!("{} ({detail})", refusal.reason),
        None => refusal.reason.to_owned(),
    };
    text.push_str(place);
    if let Some(hint) = hint(Reader::Mcp, refusal) {
        text.push_str(". ");
        text.push_str(&hint);
    }
    text
}

/// What a bridge tool's arguments name: `app` and `file`, `ref`, or the
/// first of `refs`.
pub(crate) fn provenance(arguments: &Value) -> String {
    let text = |key: &str| arguments[key].as_str().unwrap_or_default();
    let refs = arguments["refs"].as_array().map_or(&[][..], Vec::as_slice);
    match (text("app"), text("file"), text("ref")) {
        ("", "", "") => match refs {
            [] => String::new(),
            [only] => only.as_str().unwrap_or_default().to_owned(),
            [first, rest @ ..] => format!(
                "{} and {} more",
                first.as_str().unwrap_or_default(),
                rest.len()
            ),
        },
        ("", "", r) => r.to_owned(),
        (app, "", _) => app.to_owned(),
        (app, file, _) => format!("{app} {file}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mirror_says_where_and_how_data_broke_its_schema_on_either_road() {
        let data = serde_json::json!({
            "reason": "schema_violation", "keyword": "required", "pointer": "/items/0"
        });
        let said = r#"schema_violation (keyword="required", pointer="/items/0")"#;
        assert_eq!(refusal(&data), said);
        let raw = RawValue::from_string(data.to_string()).unwrap();
        assert_eq!(refusal_of(&raw), said, "from the core's exact text too");
        let top =
            serde_json::json!({"reason": "schema_violation", "keyword": "type", "pointer": ""});
        assert_eq!(
            refusal(&top),
            r#"schema_violation (keyword="type", pointer="")"#,
            "the whole file, by its empty pointer"
        );
        let denied = serde_json::json!({"reason": "forbidden", "detail": "read_only"});
        assert!(
            refusal(&denied).starts_with("forbidden (read_only). "),
            "{}",
            refusal(&denied)
        );
    }

    #[test]
    fn a_mirror_past_its_limit_is_cut_at_a_character_and_says_so() {
        let max = as_usize::MCP_TOOL_RESULT_MAX_BYTES;
        let fits = "a".repeat(max);
        assert_eq!(within_limit(fits.clone()), fits, "up to the limit, whole");
        // A two-byte letter straddles the cut, so the cut comes before it.
        let over = format!("{}é{}", "a".repeat(max - 4), "b".repeat(8));
        let cut = within_limit(over);
        assert!(cut.len() <= max, "{}", cut.len());
        assert!(cut.ends_with("a…"), "{}", &cut[cut.len() - 8..]);
        assert_eq!(cut.len(), max - 4 + "…".len());
    }
}
