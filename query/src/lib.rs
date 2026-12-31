//! `artidir-query`: one read-only statement on one SQLite database, for the
//! core that allowed it (decision 61). `query/README.md` owns the request,
//! the answer, and what the statement may do.
//!
//! The database is another program's, and may be one a stranger made: it is
//! opened to read, its schema is not trusted, an authorizer that denies by
//! default judges the statement, and the time, the rows, the bytes, and the
//! memory it takes are bounded. The process that starts this one ends it if
//! it outlives them.

use artidir_base::base64;
use artidir_base::limits::{QUERY_BUSY_MS, QUERY_MAX_MS, as_usize};
use rusqlite::config::DbConfig;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::limits::Limit;
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{Connection, ErrorCode, OpenFlags, params_from_iter};
use serde_json::{Value, json};
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The memory SQLite may take, for sorting and grouping above all: with
/// temporary tables in memory, none of the database is written elsewhere.
const HEAP_MAX_BYTES: i64 = 256 * 1024 * 1024;

/// The longest string, blob, or row SQLite may hold.
const VALUE_MAX_BYTES: i32 = 64 * 1024 * 1024;

/// How many steps of SQLite's machine pass between two looks at the clock.
const STEPS_PER_LOOK: i32 = 1000;

/// The largest integer a page's number holds exactly, 2^53 − 1.
const EXACT_MAX: i64 = 9_007_199_254_740_991;

/// How much of what SQLite says of a statement is answered, in characters.
const MESSAGE_MAX_CHARS: usize = 500;

/// Built-in functions a statement may not call: one loads code, and one
/// tells or takes an address in this process.
const FUNCTIONS_DENIED: [&str; 2] = ["load_extension", "fts3_tokenizer"];

/// One request: the file, as the core saw it, and the statement.
struct Request {
    path: String,
    /// The (device, inode) the core saw at the path.
    identity: (u64, u64),
    sql: String,
    params: Vec<Sql>,
}

impl Request {
    fn parse(bytes: &[u8]) -> Option<Request> {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        Some(Request {
            path: value["path"].as_str()?.to_owned(),
            identity: (value["device"].as_u64()?, value["inode"].as_u64()?),
            sql: value["sql"].as_str()?.to_owned(),
            params: value["params"]
                .as_array()?
                .iter()
                .map(sql_value)
                .collect::<Option<_>>()?,
        })
    }
}

/// A value to bind: a string, a number, or null.
fn sql_value(value: &Value) -> Option<Sql> {
    match value {
        Value::Null => Some(Sql::Null),
        Value::String(text) => Some(Sql::Text(text.clone())),
        Value::Number(number) => number
            .as_i64()
            .map(Sql::Integer)
            .or_else(|| number.as_f64().map(Sql::Real)),
        _ => None,
    }
}

/// Why a statement has no answer: the word the core maps to its error, and
/// what SQLite said, only of the statement and never of the file.
struct Refusal {
    error: &'static str,
    message: Option<String>,
}

impl From<&'static str> for Refusal {
    fn from(error: &'static str) -> Refusal {
        Refusal {
            error,
            message: None,
        }
    }
}

/// The answer to `request` as one line of JSON; none when it is no request.
pub fn answer(request: &[u8]) -> Option<String> {
    let request = Request::parse(request)?;
    let read = (|| {
        is_still(&request)?;
        let read = read(&request)?;
        is_still(&request)?;
        Ok::<_, Refusal>(read)
    })();
    Some(read.unwrap_or_else(|refusal| {
        let message = refusal
            .message
            .map(|text| text.chars().take(MESSAGE_MAX_CHARS).collect::<String>());
        json!({ "error": refusal.error, "message": message }).to_string()
    }))
}

/// Whether the file the core saw is still the one at its path. It is not
/// opened here: SQLite's locks are the process's, and closing a second
/// descriptor of the file would drop them.
fn is_still(request: &Request) -> Result<(), Refusal> {
    match std::fs::symlink_metadata(&request.path) {
        Ok(meta) if (meta.dev(), meta.ino()) == request.identity && meta.is_file() => Ok(()),
        Ok(_) => Err("replaced".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err("replaced".into()),
        Err(_) => Err("denied".into()),
    }
}

/// Runs the statement and reads all it answers with; the database is closed
/// when this returns.
fn read(request: &Request) -> Result<String, Refusal> {
    let end = Instant::now() + Duration::from_millis(QUERY_MAX_MS);
    // By its plain path, never as a URI, which could say the file never
    // changes or that nobody else locks it.
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NOFOLLOW
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let denied = Arc::new(AtomicBool::new(false));
    let refuse = |error: rusqlite::Error| refusal(error, denied.load(Ordering::Relaxed));
    let mut db = Connection::open_with_flags(&request.path, flags).map_err(refuse)?;
    prepare(&mut db, end, &denied).map_err(refuse)?;
    let mut statement = db.prepare(&request.sql).map_err(refuse)?;
    if !statement.readonly() {
        return Err("not_a_read".into());
    }
    let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
    if columns.is_empty() {
        return Err(Refusal {
            error: "sql",
            message: Some("the statement gives no columns".to_owned()),
        });
    }
    let head = json!(columns).to_string();
    let mut bytes = head.len();
    if bytes > as_usize::QUERY_RESULT_MAX_BYTES {
        return Err(Refusal {
            error: "sql",
            message: Some("the names of the columns are too long".to_owned()),
        });
    }
    let mut lines: Vec<String> = Vec::new();
    let mut truncated = false;
    let mut rows = statement
        .query(params_from_iter(&request.params))
        .map_err(refuse)?;
    'rows: while let Some(row) = rows.next().map_err(refuse)? {
        if lines.len() >= as_usize::QUERY_ROWS_MAX {
            truncated = true;
            break;
        }
        // Counted by the value: a row of many wide ones is let go of before
        // it is gathered whole.
        bytes += "[],".len();
        let mut cells = Vec::with_capacity(columns.len());
        for at in 0..columns.len() {
            let value = row.get_ref(at).map_err(refuse)?;
            // One the answer has no room for as it is has none as JSON
            // either: it is let go of before three copies of it are made.
            if let ValueRef::Text(raw) | ValueRef::Blob(raw) = value
                && bytes + raw.len() > as_usize::QUERY_RESULT_MAX_BYTES
            {
                truncated = true;
                break 'rows;
            }
            let text = cell(value).to_string();
            bytes += text.len() + 1;
            if bytes > as_usize::QUERY_RESULT_MAX_BYTES {
                truncated = true;
                break 'rows;
            }
            cells.push(text);
        }
        lines.push(format!("[{}]", cells.join(",")));
    }
    Ok(format!(
        "{{\"columns\":{head},\"rows\":[{}],\"truncated\":{truncated}}}",
        lines.join(",")
    ))
}

/// Bounds the connection before it sees the statement: what SQLite may
/// take, how long it may wait and run, and, last, what a statement may do.
fn prepare(db: &mut Connection, end: Instant, denied: &Arc<AtomicBool>) -> rusqlite::Result<()> {
    db.busy_timeout(Duration::from_millis(QUERY_BUSY_MS))?;
    db.progress_handler(STEPS_PER_LOOK, Some(move || Instant::now() > end))?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, VALUE_MAX_BYTES)?;
    db.pragma_update(None, "temp_store", "MEMORY")?;
    db.pragma_update_and_check(None, "hard_heap_limit", HEAP_MAX_BYTES, |_| Ok(()))?;
    let denied = Arc::clone(denied);
    db.authorizer(Some(move |context: AuthContext<'_>| {
        if may(&context.action) {
            Authorization::Allow
        } else {
            denied.store(true, Ordering::Relaxed);
            Authorization::Deny
        }
    }))
}

/// What a statement may do: select, read a column, call a built-in
/// function, and recurse. `data_version` is what a full-text index asks
/// itself as it is read, and changes nothing.
fn may(action: &AuthAction<'_>) -> bool {
    match action {
        AuthAction::Select | AuthAction::Read { .. } | AuthAction::Recursive => true,
        AuthAction::Function { function_name } => !FUNCTIONS_DENIED
            .iter()
            .any(|denied| denied.eq_ignore_ascii_case(function_name)),
        AuthAction::Pragma {
            pragma_name,
            pragma_value: None,
        } => pragma_name.eq_ignore_ascii_case("data_version"),
        _ => false,
    }
}

/// One value of a row. An integer a page's number would not hold exactly is
/// a string, a blob is base64 under its name, and a real JSON has no number
/// for, an infinity, is null.
fn cell(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(n) if (-EXACT_MAX..=EXACT_MAX).contains(&n) => n.into(),
        ValueRef::Integer(n) => n.to_string().into(),
        ValueRef::Real(n) => n.into(),
        ValueRef::Text(text) => String::from_utf8_lossy(text).into(),
        ValueRef::Blob(bytes) => json!({ "base64": base64::encode(bytes) }),
    }
}

/// What kept a statement from its answer, by SQLite's own code.
fn refusal(error: rusqlite::Error, denied: bool) -> Refusal {
    /// SQLite's code for a database in write-ahead mode whose folder this
    /// user may not write its index in.
    const READONLY_DIRECTORY: i32 = 1544;
    if denied {
        return "not_a_read".into();
    }
    let (code, message) = match error {
        rusqlite::Error::MultipleStatement => return "not_a_read".into(),
        rusqlite::Error::SqliteFailure(code, message) => (Some(code), message),
        rusqlite::Error::SqlInputError { error, msg, .. } => (Some(error), Some(msg)),
        rusqlite::Error::InvalidParameterCount(given, wanted) => (
            None,
            Some(format!(
                "{given} values for a statement that takes {wanted}"
            )),
        ),
        other => (None, Some(other.to_string())),
    };
    match code.map(|code| (code.code, i32::from(code.extended_code))) {
        Some((ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked, _)) => "locked".into(),
        Some((ErrorCode::OperationInterrupted, _)) => "timed_out".into(),
        Some((ErrorCode::ReadOnly, READONLY_DIRECTORY))
        | Some((ErrorCode::CannotOpen | ErrorCode::PermissionDenied, _)) => "denied".into(),
        Some((ErrorCode::ReadOnly, _)) => "needs_recovery".into(),
        Some((ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt, _)) => "not_a_database".into(),
        Some((ErrorCode::AuthorizationForStatementDenied, _)) => "not_a_read".into(),
        Some((ErrorCode::SystemIoFailure, _)) => "failed".into(),
        _ => Refusal {
            error: "sql",
            message,
        },
    }
}
