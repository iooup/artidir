//! The format's shapes (`spec/format.md` §3.5) for a program that carries
//! an outbox out, `artidir take` and `artidir settle` (`spec/cli.md` §1),
//! to judge the files it reads as a write of them is judged: by the same
//! schemas, compiled once in `core/shape`, and the one rule they cannot
//! state, that an outbox file's `id` is its name without `.json`, in any
//! spelling a filesystem may treat as the same.

use crate::shape::{self, Shape};
use crate::store::Rejection;
use serde_json::Value;

/// One of the shapes an app's manifest names files for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileShape {
    /// One thing the user asks of the app's agents.
    Outbox,
    /// What became of each outbox file.
    Receipts,
    /// What the app's agents wait for from the user.
    Waiting,
}

/// Where a value first breaks its shape, as a write of it is told
/// (`spec/api.md` §5, `schema_violation`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeFailure {
    /// The JSON Pointer of the first failure.
    pub pointer: String,
    /// The keyword that failed.
    pub keyword: String,
}

/// The name of an outbox file without its `.json`, as its shape reads the
/// `id` it must hold: none when the name is not a `.json` file's in any
/// spelling that folds to it, as a write of it is not judged as one.
pub fn outbox_stem(name: &str) -> Option<&str> {
    crate::schema::is_json(name).then(|| shape::stem(name))
}

/// Whether `value`, the content of the file named `name`, has the shape
/// `shape`: `None` when it does, otherwise its first failure. A shape that
/// could not be built fails every value, as it keeps its files read-only.
pub fn shape_failure(shape: FileShape, name: &str, value: &Value) -> Option<ShapeFailure> {
    let shape = match shape {
        FileShape::Outbox => Shape::Outbox,
        FileShape::Receipts => Shape::Receipts,
        FileShape::Waiting => Shape::Waiting,
    };
    match shape::check(shape, name, value) {
        Ok(()) => None,
        Err(Rejection::Schema { pointer, keyword }) => Some(ShapeFailure { pointer, keyword }),
        Err(_) => Some(ShapeFailure {
            pointer: String::new(),
            keyword: "unavailable".to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{FileShape, ShapeFailure, outbox_stem, shape_failure};
    use serde_json::json;

    #[test]
    fn an_outbox_files_name_is_read_as_its_shape_reads_it() {
        assert_eq!(outbox_stem("m-1.json"), Some("m-1"));
        assert_eq!(outbox_stem("m-1.JSON"), Some("m-1"));
        // The long s folds to s, and is two bytes.
        assert_eq!(outbox_stem("m-1.j\u{17f}on"), Some("m-1"));
        assert_eq!(outbox_stem("m-1.txt"), None);
        assert_eq!(outbox_stem("json"), None);
    }

    #[test]
    fn a_file_is_judged_by_its_shape_and_an_outbox_file_by_its_name() {
        let asked = json!({ "version": 1, "id": "m-1", "at": "2026-12-19T10:15:00+03:00", "kind": "message" });
        assert_eq!(shape_failure(FileShape::Outbox, "m-1.json", &asked), None);
        assert_eq!(
            shape_failure(FileShape::Outbox, "m-2.json", &asked),
            Some(ShapeFailure {
                pointer: "/id".to_owned(),
                keyword: "const".to_owned()
            })
        );
        let answer = json!({ "version": 1, "id": "a-1", "at": "2026-12-19T10:15:00Z", "kind": "answer", "item": "run-42" });
        assert!(shape_failure(FileShape::Outbox, "a-1.json", &answer).is_some());
        let receipts = json!({ "version": 1, "items": [{ "id": "m-1", "status": "pending", "at": "2026-12-19T10:15:04Z" }] });
        assert_eq!(
            shape_failure(FileShape::Receipts, "receipts.json", &receipts),
            None
        );
        let wrong = json!({ "version": 1, "items": [{ "id": "m-1", "status": "working", "at": "2026-12-19T10:15:04Z" }] });
        assert!(shape_failure(FileShape::Receipts, "receipts.json", &wrong).is_some());
        let waiting = json!({ "version": 1, "items": [{ "id": "run-42", "digest": "sha256:9f2c", "since": "2026-12-19T10:14:00+03:00", "title": "Run the tests", "kind": "allow" }] });
        assert_eq!(
            shape_failure(FileShape::Waiting, "waiting.json", &waiting),
            None
        );
    }
}
