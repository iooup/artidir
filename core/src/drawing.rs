//! `core/drawing`: the drawing an app's manifest holds for its icon
//! (`spec/format.md` §3.10): parts, each a path in a square of 128 and how
//! it is lit, one of them by a value the app's tile gives. Pure, and total:
//! a drawing with anything else in it is none, with where it goes wrong.
//!
//! A path leaves here as the numbers of its lines and curves alone, all
//! absolute, so a window draws an icon without reading SVG.

use crate::tile::Mark;
use artidir_base::jsontext::pointer_to as pointer;
use serde_json::{Map, Value};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::fmt::Write as _;

/// The most parts of a drawing, and the characters of their paths together.
pub(crate) const PARTS_MAX: usize = 32;
pub(crate) const PATHS_MAX_CHARS: usize = 8000;
/// The widest line of a part, and the farthest a number of a path is from
/// 0: the square is 128 wide, and what leaves it is cut.
const LINE_MAX: f64 = 64.0;
const NUMBER_MAX: f64 = 1000.0;
/// How brightly a dim part is lit, and the least a value lights one, so
/// what is there never looks like a place cut into the glass.
const DIM: f64 = 0.5;
const LEAST: f64 = 0.35;

/// How a part is lit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Light {
    /// In the app's accent.
    Lit,
    /// In the accent, at half its light.
    Dim,
    /// The one point the drawing turns on; from a value, what is new.
    Amber,
    /// Cut into the glass, unlit.
    Cut,
    /// Taken out of the parts under it.
    Clear,
}

impl Light {
    pub(crate) const ALL: [Light; 5] = [
        Light::Lit,
        Light::Dim,
        Light::Amber,
        Light::Cut,
        Light::Clear,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Light::Lit => "lit",
            Light::Dim => "dim",
            Light::Amber => "amber",
            Light::Cut => "cut",
            Light::Clear => "clear",
        }
    }
}

/// One part of a drawing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Part {
    /// `M`, `L`, `C`, and `Z` alone, absolute, a space between any two.
    pub(crate) path: String,
    /// The width of the line along the path; the path is filled without.
    pub(crate) line: Option<f64>,
    pub(crate) light: Light,
    /// Which of the tile's values lights it.
    pub(crate) value: Option<usize>,
}

impl Part {
    /// How the part is lit now, and how brightly: as it was drawn, until
    /// `values` gives it a value.
    pub(crate) fn lit(&self, values: Option<&[Mark]>) -> (Light, f64) {
        let given = self
            .value
            .and_then(|index| values?.get(index))
            .filter(|_| self.light != Light::Clear);
        match (given, self.light) {
            (Some(mark), _) if mark.new => (Light::Amber, 1.0),
            (Some(mark), _) => match mark.value {
                Some(value) if value > 0.0 => (Light::Lit, LEAST + (1.0 - LEAST) * value.min(1.0)),
                _ => (Light::Cut, 1.0),
            },
            (None, Light::Dim) => (Light::Lit, DIM),
            (None, light) => (light, 1.0),
        }
    }

    /// The part as a normalized manifest gives it.
    pub(crate) fn normalized(&self) -> Value {
        let mut out = Map::new();
        out.insert("d".to_owned(), Value::from(self.path.clone()));
        if let Some(line) = self.line {
            out.insert("line".to_owned(), Value::from(line));
        }
        out.insert("light".to_owned(), Value::from(self.light.name()));
        if let Some(value) = self.value {
            out.insert("value".to_owned(), Value::from(value));
        }
        Value::Object(out)
    }
}

/// The parts of `drawing`, in the order they are drawn, or a JSON Pointer
/// to the first thing in it that is not one.
pub(crate) fn parse(drawing: &Value) -> Result<Vec<Part>, String> {
    let at = |segments: &[&str]| pointer(&[&["drawing"], segments].concat());
    let parts = drawing
        .as_array()
        .filter(|parts| !parts.is_empty() && parts.len() <= PARTS_MAX)
        .ok_or_else(|| at(&[]))?;
    let mut left = PATHS_MAX_CHARS;
    let mut read = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let index = index.to_string();
        let part = part.as_object().ok_or_else(|| at(&[&index]))?;
        let text = part.get("d").and_then(Value::as_str);
        let path = text.and_then(|text| {
            left = left.checked_sub(text.chars().count())?;
            path(text)
        });
        let line = match part.get("line") {
            None => None,
            Some(line) => Some(
                line.as_f64()
                    .filter(|line| *line > 0.0 && *line <= LINE_MAX)
                    .ok_or_else(|| at(&[&index, "line"]))?,
            ),
        };
        let light = match part.get("light") {
            None => Light::Lit,
            Some(name) => Light::ALL
                .into_iter()
                .find(|light| name.as_str() == Some(light.name()))
                .ok_or_else(|| at(&[&index, "light"]))?,
        };
        let value = match part.get("value") {
            None => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .and_then(|value| usize::try_from(value).ok())
                    .filter(|value| *value < PARTS_MAX)
                    .ok_or_else(|| at(&[&index, "value"]))?,
            ),
        };
        read.push(Part {
            path: path.ok_or_else(|| at(&[&index, "d"]))?,
            line,
            light,
            value,
        });
    }
    Ok(read)
}

type Point = (f64, f64);

/// SVG path data as the lines and curves it draws, all absolute. None for
/// text that is no path data, or that begins with anything but a move.
fn path(text: &str) -> Option<String> {
    let mut read = Reader { rest: text };
    let mut out = String::new();
    let (mut at, mut start): (Point, Point) = ((0.0, 0.0), (0.0, 0.0));
    // The last control point, for a curve that goes on smoothly.
    let mut cubic: Option<Point> = None;
    let mut quadratic: Option<Point> = None;
    let mut command = read.command()?;
    if !command.eq_ignore_ascii_case(&'M') {
        return None;
    }
    loop {
        let from = if command.is_ascii_lowercase() {
            at
        } else {
            (0.0, 0.0)
        };
        let upper = command.to_ascii_uppercase();
        let (last_cubic, last_quadratic) = (cubic.take(), quadratic.take());
        let mirrored =
            |last: Option<Point>| last.map_or(at, |(x, y)| (2.0 * at.0 - x, 2.0 * at.1 - y));
        match upper {
            'M' | 'L' => {
                at = read.point(from)?;
                if upper == 'M' {
                    start = at;
                }
                put(&mut out, upper, &[at]);
            }
            'H' => {
                at.0 = from.0 + read.number()?;
                put(&mut out, 'L', &[at]);
            }
            'V' => {
                at.1 = from.1 + read.number()?;
                put(&mut out, 'L', &[at]);
            }
            'C' | 'S' => {
                let first = if upper == 'C' {
                    read.point(from)?
                } else {
                    mirrored(last_cubic)
                };
                let second = read.point(from)?;
                at = read.point(from)?;
                cubic = Some(second);
                put(&mut out, 'C', &[first, second, at]);
            }
            'Q' | 'T' => {
                let control = if upper == 'Q' {
                    read.point(from)?
                } else {
                    mirrored(last_quadratic)
                };
                let to = read.point(from)?;
                let toward = |end: Point| {
                    (
                        end.0 + (control.0 - end.0) * 2.0 / 3.0,
                        end.1 + (control.1 - end.1) * 2.0 / 3.0,
                    )
                };
                put(&mut out, 'C', &[toward(at), toward(to), to]);
                quadratic = Some(control);
                at = to;
            }
            'A' => {
                let radii = (read.number()?.abs(), read.number()?.abs());
                let turn = read.number()?.to_radians();
                let (large, sweep) = (read.flag()?, read.flag()?);
                let to = read.point(from)?;
                arc(&mut out, at, radii, turn, large, sweep, to);
                at = to;
            }
            'Z' => {
                put(&mut out, 'Z', &[]);
                at = start;
            }
            _ => return None,
        }
        match read.command() {
            Some(next) => command = next,
            None if read.rest.is_empty() => return Some(out),
            // Numbers after a command's own say it again; after a move,
            // they are lines.
            None => match command {
                'Z' | 'z' => return None,
                'M' => command = 'L',
                'm' => command = 'l',
                _ => {}
            },
        }
    }
}

/// Writes one command and its points, each number to a hundredth.
fn put(out: &mut String, command: char, points: &[Point]) {
    if !out.is_empty() {
        out.push(' ');
    }
    out.push(command);
    for number in points.iter().flat_map(|(x, y)| [x, y]) {
        // Adding 0 makes -0 a 0.
        let _ = write!(out, " {}", (number * 100.0).round() / 100.0 + 0.0);
    }
}

/// An arc of an ellipse as curves, a quarter turn each at most
/// (SVG 2, appendix B.2.4 and B.2.5).
fn arc(
    out: &mut String,
    from: Point,
    radii: Point,
    turn: f64,
    large: bool,
    sweep: bool,
    to: Point,
) {
    // Ends in one place draw nothing, and are too near to divide by; a
    // circle written as one arc leaves a gap far wider than this.
    if (from.0 - to.0).hypot(from.1 - to.1) < 1e-9 {
        return;
    }
    let (mut rx, mut ry) = radii;
    // An ellipse thinner than a path's own hundredth is a line, and its
    // radius too small to divide by.
    if rx < 0.001 || ry < 0.001 {
        put(out, 'L', &[to]);
        return;
    }
    let (sin, cos) = turn.sin_cos();
    let half = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
    let near = (cos * half.0 + sin * half.1, cos * half.1 - sin * half.0);
    // Radii too small to reach are as large as they must be.
    let reach = (near.0 / rx).powi(2) + (near.1 / ry).powi(2);
    if reach > 1.0 {
        rx *= reach.sqrt();
        ry *= reach.sqrt();
    }
    let across = (rx * near.1).powi(2) + (ry * near.0).powi(2);
    let side = (((rx * ry).powi(2) - across) / across).max(0.0).sqrt();
    let side = if large == sweep { -side } else { side };
    let middle = (side * rx * near.1 / ry, -side * ry * near.0 / rx);
    let center = (
        cos * middle.0 - sin * middle.1 + (from.0 + to.0) / 2.0,
        sin * middle.0 + cos * middle.1 + (from.1 + to.1) / 2.0,
    );
    let angle = |x: f64, y: f64| ((y - middle.1) / ry).atan2((x - middle.0) / rx);
    let first = angle(near.0, near.1);
    let mut swept = angle(-near.0, -near.1) - first;
    if sweep && swept < 0.0 {
        swept += TAU;
    } else if !sweep && swept > 0.0 {
        swept -= TAU;
    }
    // A little under a quarter, so a half turn is two curves, not three.
    let count = ((swept.abs() / FRAC_PI_2) - 1e-6).ceil().clamp(1.0, 4.0);
    let step = swept / count;
    let reach = 4.0 / 3.0 * (step / 4.0).tan();
    let on = |x: f64, y: f64| {
        (
            center.0 + rx * x * cos - ry * y * sin,
            center.1 + rx * x * sin + ry * y * cos,
        )
    };
    let mut a = first;
    let mut left = count;
    while left > 0.0 {
        let b = a + step;
        let end = if left > 1.0 { on(b.cos(), b.sin()) } else { to };
        put(
            out,
            'C',
            &[
                on(a.cos() - reach * a.sin(), a.sin() + reach * a.cos()),
                on(b.cos() + reach * b.sin(), b.sin() - reach * b.cos()),
                end,
            ],
        );
        a = b;
        left -= 1.0;
    }
}

/// Path data, read from its start.
struct Reader<'a> {
    rest: &'a str,
}

impl Reader<'_> {
    /// Past the white space, and one comma among it when `comma`.
    fn skip(&mut self, comma: bool) {
        let space = |text: &str| {
            text.trim_start_matches([' ', '\t', '\n', '\r', '\u{c}'])
                .len()
        };
        self.rest = &self.rest[self.rest.len() - space(self.rest)..];
        if comma && let Some(rest) = self.rest.strip_prefix(',') {
            self.rest = &rest[rest.len() - space(rest)..];
        }
    }

    /// The letter of a command, when one is next.
    fn command(&mut self) -> Option<char> {
        self.skip(false);
        let letter = self.rest.chars().next().filter(char::is_ascii_alphabetic)?;
        self.rest = &self.rest[1..];
        Some(letter)
    }

    fn number(&mut self) -> Option<f64> {
        self.skip(true);
        let bytes = self.rest.as_bytes();
        let digits = |mut end: usize| {
            while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
            end
        };
        let signed = |at: usize| at + usize::from(matches!(bytes.get(at), Some(b'+' | b'-')));
        let mut end = digits(signed(0));
        if bytes.get(end) == Some(&b'.') {
            end = digits(end + 1);
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let exponent = signed(end + 1);
            if digits(exponent) > exponent {
                end = digits(exponent);
            }
        }
        let (text, rest) = self.rest.split_at(end);
        let number = text.parse::<f64>().ok()?;
        self.rest = rest;
        (number.abs() <= NUMBER_MAX).then_some(number)
    }

    /// An arc's flag, which needs nothing between it and what follows.
    fn flag(&mut self) -> Option<bool> {
        self.skip(true);
        let flag = match self.rest.as_bytes().first()? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.rest = &self.rest[1..];
        Some(flag)
    }

    fn point(&mut self, from: Point) -> Option<Point> {
        Some((from.0 + self.number()?, from.1 + self.number()?))
    }
}

#[cfg(test)]
mod tests {
    use super::{Light, PARTS_MAX, PATHS_MAX_CHARS, parse, path};
    use crate::tile::Mark;
    use serde_json::{Value, json};

    fn drawn(text: &str) -> String {
        path(text).unwrap_or_else(|| panic!("{text}"))
    }

    /// Every way SVG writes a line or a curve is the same few commands.
    #[test]
    fn a_path_leaves_as_absolute_lines_and_curves() {
        assert_eq!(
            drawn("M10 20h5v-5H0V0z"),
            "M 10 20 L 15 20 L 15 15 L 0 15 L 0 0 Z"
        );
        assert_eq!(drawn("m1,2 3,4-1-1"), "M 1 2 L 4 6 L 3 5");
        assert_eq!(drawn("M.5.25 1e1-.5"), "M 0.5 0.25 L 10 -0.5");
        // A move after a close starts from where the last one began.
        assert_eq!(drawn("M5 5L9 5zm1 1l1 0"), "M 5 5 L 9 5 Z M 6 6 L 7 6");
        assert_eq!(
            drawn("M0 0C1 2 3 4 5 6S9 9 10 10s1 1 2 2"),
            "M 0 0 C 1 2 3 4 5 6 C 7 8 9 9 10 10 C 11 11 11 11 12 12"
        );
        assert_eq!(
            drawn("M0 0Q3 3 6 0T12 0"),
            "M 0 0 C 2 2 4 2 6 0 C 8 -2 10 -2 12 0"
        );
        // A quarter of a circle, with its flags run together; a half is two.
        assert_eq!(
            drawn("M10 0a10 10 0 0110 10"),
            "M 10 0 C 15.52 0 20 4.48 20 10"
        );
        assert_eq!(
            drawn("M0 10A10 10 0 0 1 20 10"),
            "M 0 10 C 0 4.48 4.48 0 10 0 C 15.52 0 20 4.48 20 10"
        );
        // Radii that cannot reach grow until they do; without any, a line.
        assert_eq!(
            drawn("M0 10A1 1 0 0 1 20 10"),
            drawn("M0 10A10 10 0 0 1 20 10")
        );
        assert_eq!(drawn("M0 0A0 5 0 0 1 9 9"), "M 0 0 L 9 9");
        assert_eq!(drawn("M0 0A1e-300 5 0 0 1 9 9"), "M 0 0 L 9 9");
        assert_eq!(drawn("M0 0A10 10 0 0 1 1e-160 1e-160"), "M 0 0");
    }

    #[test]
    fn what_is_no_path_is_none() {
        for text in [
            "",
            " ",
            "10 10",
            "L10 10",
            "M 10",
            "M10 10L",
            "M10 10X5",
            "M10 10Z5 5",
            "M1 1,,2 2",
            "M1 1A5 5 0 2 1 9 9",
            "M1001 0",
            "M1e999 0",
            "Mnan 0",
            "M1 1 L 2 2 é",
            "M0 0url(#a)",
        ] {
            assert_eq!(path(text), None, "{text}");
        }
    }

    #[test]
    fn a_drawing_with_anything_else_in_it_is_none_and_says_where() {
        let at = |drawing: Value| parse(&drawing).unwrap_err();
        let part = json!({ "d": "M0 0H9" });
        assert_eq!(at(json!("M0 0H9")), "/drawing");
        assert_eq!(at(json!([])), "/drawing");
        assert_eq!(at(json!(vec![part.clone(); PARTS_MAX + 1])), "/drawing");
        assert_eq!(at(json!([part, "M0 0"])), "/drawing/1");
        assert_eq!(at(json!([{ "line": 4 }])), "/drawing/0/d");
        assert_eq!(at(json!([{ "d": "M0 0", "line": 0 }])), "/drawing/0/line");
        assert_eq!(
            at(json!([{ "d": "M0 0", "light": "gold" }])),
            "/drawing/0/light"
        );
        assert_eq!(
            at(json!([{ "d": "M0 0", "value": -1 }])),
            "/drawing/0/value"
        );
        let long = format!("M0 0{}", " ".repeat(PATHS_MAX_CHARS - 4));
        assert!(parse(&json!([{ "d": long }])).is_ok());
        assert_eq!(at(json!([{ "d": long }, part])), "/drawing/1/d");
    }

    /// Without its value a part is as it was drawn, so an icon never waits
    /// for an agent's first run to look like its app.
    #[test]
    fn a_part_is_as_it_was_drawn_until_its_value_comes() {
        let lit = |light: &str, values: Option<&[Mark]>| {
            let parts = parse(&json!([{ "d": "M0 0H9", "light": light, "value": 1 }])).unwrap();
            parts[0].lit(values)
        };
        let mark = |value: Option<f64>, new| Mark { value, new };
        let one = |value, new| [mark(Some(1.0), false), mark(value, new)];
        assert_eq!(lit("dim", None), (Light::Lit, 0.5));
        assert_eq!(lit("amber", Some(&[])), (Light::Amber, 1.0));
        assert_eq!(
            lit("amber", Some(&one(Some(1.0), false))),
            (Light::Lit, 1.0)
        );
        assert_eq!(lit("lit", Some(&one(Some(0.2), true))), (Light::Amber, 1.0));
        assert_eq!(lit("lit", Some(&one(Some(9.0), false))), (Light::Lit, 1.0));
        assert_eq!(lit("lit", Some(&one(None, false))), (Light::Cut, 1.0));
        assert_eq!(lit("lit", Some(&one(Some(0.0), false))), (Light::Cut, 1.0));
        assert!(lit("lit", Some(&one(Some(0.01), false))).1 > 0.35);
        assert_eq!(
            lit("clear", Some(&one(Some(1.0), true))),
            (Light::Clear, 1.0)
        );
    }
}
