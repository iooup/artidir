//! `core/tile`: the line and the count an app's tile shows, and the values
//! its icon is drawn with (`spec/format.md` §3.4): what the bytes of the
//! file its manifest names give, by the pointers the manifest names. Pure,
//! and total: a file
//! that is too large or not JSON, a pointer that names nothing, and a value
//! of another type each give nothing, and none is an error. The line is
//! untrusted text, so it leaves here as one line without the characters
//! the rule that shows text writes out (`core/report`).

use crate::limits::as_usize::TILE_LINE_MAX_CHARS;
use crate::limits::{TILE_COUNT_MAX, TILE_FILE_MAX_BYTES};
use crate::manifest::{IconShape, Tile, TileShape};
use crate::report::{Fate, judged, kept};
use serde_json::Value;

/// What a tile gives now.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Shown {
    pub(crate) line: Option<String>,
    pub(crate) count: Option<u64>,
    pub(crate) drawn: Option<Drawn>,
    /// The values as the file gives them, for the parts of the app's own
    /// drawing (`core/drawing`).
    pub(crate) values: Option<Vec<Mark>>,
}

impl Shown {
    /// Whether the tile gives no line, no count, and nothing to draw.
    pub(crate) fn is_empty(&self) -> bool {
        self.line.is_none() && self.count.is_none() && self.drawn.is_none()
    }
}

/// What an app's icon is drawn from now: a shape, and its values.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Drawn {
    pub(crate) shape: &'static str,
    pub(crate) values: Vec<Mark>,
    /// Whether the file gave a value outside what the shape draws, which
    /// is drawn as the nearest it does.
    pub(crate) clamped: bool,
}

/// One value of a drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mark {
    /// None for a place kept for what has not come yet.
    pub(crate) value: Option<f64>,
    /// New, or waiting for the user.
    pub(crate) new: bool,
}

/// What `bytes`, the content of the file `tile` names, gives.
pub(crate) fn shown(tile: &Tile, bytes: &[u8]) -> Shown {
    if u64::try_from(bytes.len()).map_or(true, |len| len > TILE_FILE_MAX_BYTES) {
        return Shown::default();
    }
    let Ok(value) = crate::schema::parse_json(bytes) else {
        return Shown::default();
    };
    let values = value
        .pointer(&tile.values)
        .and_then(Value::as_array)
        .and_then(|values| marks(values));
    Shown {
        line: value
            .pointer(&tile.line)
            .and_then(Value::as_str)
            .and_then(line),
        count: value.pointer(&tile.count).and_then(count),
        drawn: match (tile.shape, &values) {
            (Some(TileShape::Known(shape)), Some(values)) => Some(drawn(shape, values)),
            _ => None,
        },
        values,
    }
}

/// The values of a list. None when one is no value, since a drawing that
/// leaves one out would say something the file does not.
fn marks(values: &[Value]) -> Option<Vec<Mark>> {
    values
        .iter()
        .map(|value| {
            let (number, new) = match value {
                Value::Null => {
                    return Some(Mark {
                        value: None,
                        new: false,
                    });
                }
                Value::Object(members) => (
                    members.get("value")?,
                    members.get("new").and_then(Value::as_bool) == Some(true),
                ),
                number => (number, false),
            };
            Some(Mark {
                value: Some(number.as_f64()?),
                new,
            })
        })
        .collect()
}

/// `values` as `shape` draws them: the last it has room for, each within
/// what it draws.
fn drawn(shape: &'static IconShape, values: &[Mark]) -> Drawn {
    let within = |value: f64| value.clamp(f64::from(shape.least), 1.0);
    Drawn {
        shape: shape.name,
        values: values[values.len().saturating_sub(shape.most)..]
            .iter()
            .map(|mark| Mark {
                value: mark.value.map(within),
                ..*mark
            })
            .collect(),
        clamped: values
            .iter()
            .filter_map(|mark| mark.value)
            .any(|value| within(value) != value),
    }
}

/// One line of `text`, cut at `TileLineMaxChars` ([`one_line`]).
fn line(text: &str) -> Option<String> {
    one_line(text, TILE_LINE_MAX_CHARS)
}

/// One line of untrusted `text`, as a tile's line and an item's title are
/// shown: each run of white space and control characters is one space, the
/// other characters the rule writes out are dropped, the ends are trimmed,
/// and what is left is cut at `max` characters, then cleaned again, so a
/// cut leaves no joiner without what it joins. None when nothing is left.
pub(crate) fn one_line(text: &str, max: usize) -> Option<String> {
    let mut out = String::new();
    let mut count = 0usize;
    let mut gap = false;
    for (c, fate) in judged(text) {
        if c.is_whitespace() || c.is_control() {
            gap = true;
            continue;
        }
        if fate == Fate::Out {
            continue;
        }
        let space = usize::from(gap && count > 0);
        if count + space >= max {
            break;
        }
        if space == 1 {
            out.push(' ');
        }
        out.push(c);
        count += space + 1;
        gap = false;
    }
    let out = kept(&out);
    (!out.is_empty()).then_some(out)
}

/// A count: a whole number, 0 or more, or an array's length, at most
/// `TileCountMax`.
fn count(value: &Value) -> Option<u64> {
    let count = match value {
        Value::Number(number) => number.as_u64()?,
        Value::Array(items) => u64::try_from(items.len()).unwrap_or(u64::MAX),
        _ => return None,
    };
    Some(count.min(TILE_COUNT_MAX))
}

#[cfg(test)]
mod tests {
    use super::{Mark, Shown, line, shown};
    use crate::limits::TILE_COUNT_MAX;
    use crate::limits::as_usize::{TILE_FILE_MAX_BYTES, TILE_LINE_MAX_CHARS};
    use crate::manifest::{ICON_SHAPES, Tile, TileShape};
    use crate::testing::rel;

    fn tile(line: &str, count: &str) -> Tile {
        Tile {
            file: rel("status.json"),
            line: line.to_owned(),
            count: count.to_owned(),
            values: "/values".to_owned(),
            shape: None,
        }
    }

    /// What `values` gives the shape `name`, with whether one was clamped.
    fn drawn(name: &str, values: &str) -> Option<(Vec<Mark>, bool)> {
        let tile = Tile {
            shape: Some(TileShape::named(name)),
            ..tile("/line", "/count")
        };
        let shown = shown(&tile, format!("{{ \"values\": {values} }}").as_bytes());
        assert_eq!(shown.is_empty(), shown.drawn.is_none());
        shown.drawn.map(|drawn| {
            assert_eq!(drawn.shape, name);
            (drawn.values, drawn.clamped)
        })
    }

    fn mark(value: f64) -> Mark {
        Mark {
            value: Some(value),
            new: false,
        }
    }

    fn of(text: &str) -> Shown {
        shown(&tile("/line", "/count"), text.as_bytes())
    }

    #[test]
    fn a_tile_gives_the_line_and_the_count_its_pointers_name() {
        assert_eq!(
            of(r#"{ "line": "3 builds wait", "count": 3 }"#),
            Shown {
                line: Some("3 builds wait".to_owned()),
                count: Some(3),
                drawn: None,
                values: None
            }
        );
        let deep = shown(
            &tile("/summary/0/text", "/open"),
            br#"{ "summary": [ { "text": "Two are open" } ], "open": [ {}, {} ] }"#,
        );
        assert_eq!(deep.line.as_deref(), Some("Two are open"));
        assert_eq!(deep.count, Some(2));
        // The empty pointer names the whole document.
        assert_eq!(
            shown(&tile("", "/n"), br#""All quiet""#).line.as_deref(),
            Some("All quiet")
        );
        assert_eq!(shown(&tile("/n", ""), b"[1, 2, 3]").count, Some(3));
        assert_eq!(of(r#"{ "count": 0 }"#).count, Some(0));
    }

    #[test]
    fn a_shape_draws_the_values_its_pointer_names() {
        let new = |value| Mark {
            value: Some(value),
            new: true,
        };
        let none = Mark {
            value: None,
            new: false,
        };
        assert_eq!(
            drawn(
                "bars",
                r#"[1, -0.5, null, { "value": 0.25, "new": true }, { "value": 0, "new": "yes" }]"#
            ),
            Some((
                vec![mark(1.0), mark(-0.5), none, new(0.25), mark(0.0)],
                false
            ))
        );
        // Nothing has come yet: the shape is drawn, with nothing lit.
        assert_eq!(drawn("rings", "[]"), Some((vec![], false)));
        // Only a shape with a line in its middle draws below it.
        assert_eq!(
            drawn("rings", "[-0.5, 40]"),
            Some((vec![mark(0.0), mark(1.0)], true))
        );
        assert_eq!(
            drawn("bars", "[-3, 1.01]"),
            Some((vec![mark(-1.0), mark(1.0)], true))
        );
    }

    #[test]
    fn a_shape_draws_the_last_values_it_has_room_for() {
        for shape in &ICON_SHAPES {
            let list = |count: usize| {
                let values: Vec<String> = (0..count).map(|i| format!("{}", i % 2)).collect();
                format!("[{}]", values.join(","))
            };
            let (all, _) = drawn(shape.name, &list(shape.most)).unwrap();
            assert_eq!(all.len(), shape.most, "{}", shape.name);
            let (last, _) = drawn(shape.name, &list(shape.most + 1)).unwrap();
            assert_eq!(last.len(), shape.most, "{}", shape.name);
            assert_eq!(last[0], mark(1.0), "{}: the first left", shape.name);
        }
    }

    #[test]
    fn a_list_with_anything_else_in_it_draws_nothing() {
        for values in [
            "null",
            "3",
            r#""0.5""#,
            r#"{ "a": 1 }"#,
            r#"[0.5, "half"]"#,
            "[true]",
            "[[0.5]]",
            "[{}]",
            r#"[{ "new": true }]"#,
            r#"[{ "value": null }]"#,
        ] {
            assert_eq!(drawn("grid", values), None, "{values}");
        }
        assert_eq!(drawn("sculpture", "[0.5]"), None, "an unknown shape");
    }

    #[test]
    fn what_cannot_be_read_gives_nothing_and_fails_nothing() {
        for text in [
            "",
            "{ \"line\": \"half a file",
            "\u{feff}{ \"line\": \"after a byte order mark\" }",
            "{}",
            r#"{ "line": 7, "count": "many" }"#,
            r#"{ "line": ["a"], "count": { "n": 1 } }"#,
            r#"{ "line": null, "count": -1 }"#,
            r#"{ "line": true, "count": 1.5 }"#,
            r#"{ "line": "", "count": null }"#,
            "{ \"line\": \" \\n\\t\\u202e \" }",
        ] {
            assert!(of(text).is_empty(), "{text}");
        }
        assert!(shown(&tile("/line", "/count"), b"\xff\xfe").is_empty());
        let mut large = br#"{ "line": "kept", "pad": ""#.to_vec();
        large.resize(TILE_FILE_MAX_BYTES - 2, b' ');
        large.extend_from_slice(b"\"}");
        assert_eq!(large.len(), TILE_FILE_MAX_BYTES);
        assert_eq!(
            shown(&tile("/line", "/count"), &large).line.as_deref(),
            Some("kept")
        );
        large.insert(large.len() - 2, b' ');
        assert!(shown(&tile("/line", "/count"), &large).is_empty());
    }

    #[test]
    fn a_line_is_one_line_of_text_that_moves_and_hides_nothing() {
        assert_eq!(
            line("  3 builds\n wait \u{202e}for\tyou\u{2028}now \u{200b} ").as_deref(),
            Some("3 builds wait for you now")
        );
        assert_eq!(line("a\u{1b}[31mb").as_deref(), Some("a [31mb"));
        // Persian keeps its letters and the non-joiner between letters that
        // join; the marks that reorder go, and so does a non-joiner before a
        // space, where it means nothing.
        assert_eq!(
            line("\u{200f}٣ درخواست\u{200c}ها\u{200c} منتظرند\u{061c}").as_deref(),
            Some("٣ درخواست\u{200c}ها منتظرند")
        );
        // A cut between a joiner and what it joins drops the joiner too.
        let family = "\u{1f468}\u{200d}\u{1f469}";
        let joined = format!("{}{family}", "a".repeat(TILE_LINE_MAX_CHARS - 2));
        assert_eq!(
            line(&joined),
            Some(format!("{}\u{1f468}", "a".repeat(TILE_LINE_MAX_CHARS - 2)))
        );
        assert_eq!(line(" \n\t\u{feff}"), None);
    }

    #[test]
    fn a_line_is_cut_at_its_limit_and_a_count_is_clamped() {
        let long = "ab ".repeat(TILE_LINE_MAX_CHARS);
        let cut = line(&long).unwrap();
        assert!(cut.chars().count() <= TILE_LINE_MAX_CHARS, "{cut}");
        assert!(cut.starts_with("ab ab ab") && !cut.ends_with(' '), "{cut}");
        let exact = "م".repeat(TILE_LINE_MAX_CHARS + 5);
        assert_eq!(line(&exact).unwrap().chars().count(), TILE_LINE_MAX_CHARS);
        assert_eq!(of(r#"{ "count": 5000000 }"#).count, Some(TILE_COUNT_MAX));
        assert_eq!(
            of(r#"{ "count": 18446744073709551615 }"#).count,
            Some(TILE_COUNT_MAX)
        );
        assert_eq!(of(r#"{ "count": 999999 }"#).count, Some(TILE_COUNT_MAX));
    }
}
