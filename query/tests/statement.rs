//! What one run answers, over databases made here, as `query/README.md`
//! says it. The program itself is run once, to see it read its input and
//! write its line; the rest call what it runs.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use artidir_base::limits::{QUERY_BUSY_MS, QUERY_MAX_MS, as_usize};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A folder of the test's own, removed as it ends.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path =
            std::env::temp_dir().join(format!("artidir-query-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Folder(path.canonicalize().unwrap())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// A database of three readings, and the connection that made it.
    fn database(&self, name: &str) -> (PathBuf, Connection) {
        let path = self.file(name);
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "create table reading (id integer primary key, city text, value real);
             insert into reading (city, value) values ('Rome', 21.5), ('Oslo', -3.0), ('Lima', null);",
        )
        .unwrap();
        (path, db)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The request for `sql` on the file at `path`, as the core saw it.
fn request(path: &Path, sql: &str, values: Value) -> Value {
    let meta = std::fs::symlink_metadata(path).unwrap();
    json!({ "path": path, "device": meta.dev(), "inode": meta.ino(), "sql": sql, "params": values })
}

fn answer(request: &Value) -> Value {
    serde_json::from_str(&artidir_query::answer(request.to_string().as_bytes()).unwrap()).unwrap()
}

fn ask(path: &Path, sql: &str) -> Value {
    answer(&request(path, sql, json!([])))
}

/// Every file of the folder and its bytes.
fn all(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|path| (path.clone(), std::fs::read(&path).unwrap()))
        .collect();
    files.sort();
    files
}

#[test]
fn a_statement_is_answered_with_its_columns_and_rows() {
    let folder = Folder::new("rows");
    let (path, db) = folder.database("readings.db");
    drop(db);
    let asked = request(
        &path,
        "select city, value from reading where value < ? order by city",
        json!([30]),
    );
    assert_eq!(
        answer(&asked),
        json!({ "columns": ["city", "value"], "rows": [["Oslo", -3.0], ["Rome", 21.5]], "truncated": false })
    );
}

#[test]
fn each_kind_of_value_reaches_the_page_whole() {
    let folder = Folder::new("values");
    let (path, _db) = folder.database("readings.db");
    let asked = request(
        &path,
        "select 9007199254740991, 9007199254740992, -9007199254740992, x'00ff', null, 1e999, 'ط', ?, ?",
        json!(["1", 2.5]),
    );
    assert_eq!(
        answer(&asked)["rows"][0],
        json!([
            9007199254740991_i64,
            "9007199254740992",
            "-9007199254740992",
            { "base64": "AP8=" },
            null,
            null,
            "ط",
            "1",
            2.5
        ])
    );
}

#[test]
fn a_statement_only_reads() {
    let folder = Folder::new("reads");
    let (path, db) = folder.database("readings.db");
    db.execute_batch("create view hidden as select load_extension('x') as loaded;")
        .unwrap();
    drop(db);
    let before = all(&folder.0);
    let copy = folder.file("copy.db");
    for sql in [
        "insert into reading (city) values ('Cairo')".to_owned(),
        "delete from reading".to_owned(),
        "update reading set city = 'x' returning id".to_owned(),
        "create table other (a)".to_owned(),
        "create temp table other (a)".to_owned(),
        "drop table reading".to_owned(),
        "begin immediate".to_owned(),
        "select 1; delete from reading".to_owned(),
        "select 1; select 2".to_owned(),
        format!("attach database '{}' as other", copy.display()),
        format!("vacuum into '{}'", copy.display()),
        "pragma journal_mode = delete".to_owned(),
        "pragma user_version = 7".to_owned(),
        "pragma user_version".to_owned(),
        "select * from pragma_table_info('reading')".to_owned(),
        "select load_extension('x')".to_owned(),
        "select fts3_tokenizer('simple')".to_owned(),
    ] {
        let answered = ask(&path, &sql);
        assert_eq!(answered["error"], "not_a_read", "{sql}: {answered}");
        assert_eq!(all(&folder.0), before, "{sql}");
    }
    // What the database's own schema would call is SQLite's to refuse.
    let answered = ask(&path, "select * from hidden");
    assert_eq!(answered["message"], "unsafe use of load_extension()");
}

#[test]
fn a_statement_sqlite_refuses_says_why_and_never_where_the_file_is() {
    let folder = Folder::new("why");
    let (path, _db) = folder.database("readings.db");
    for (sql, why) in [
        ("select absent from reading", "no such column: absent"),
        ("selec 1", "syntax error"),
        ("select * from missing", "no such table: missing"),
        ("select ?", "0 values for a statement that takes 1"),
        ("", "SQL is empty"),
    ] {
        let answered = ask(&path, sql);
        assert_eq!(answered["error"], "sql", "{sql}: {answered}");
        let message = answered["message"].as_str().unwrap();
        assert!(message.contains(why), "{sql}: {message}");
        assert!(!message.contains(folder.0.to_str().unwrap()), "{message}");
    }
    let long = format!("select {}", "x".repeat(10_000));
    assert!(ask(&path, &long)["message"].as_str().unwrap().len() <= 500);
}

#[test]
fn an_answer_stops_at_its_rows_and_its_bytes_and_says_so() {
    let folder = Folder::new("bounds");
    let (path, _db) = folder.database("readings.db");
    let count = "with recursive n(i) as (select 1 union all select i + 1 from n where i < 20000)";
    let many = ask(&path, &format!("{count} select i from n"));
    assert_eq!(many["truncated"], true);
    assert_eq!(
        many["rows"].as_array().unwrap().len(),
        as_usize::QUERY_ROWS_MAX
    );
    let wide = artidir_query::answer(
        request(
            &path,
            &format!("{count} select i, printf('%.*c', 100000, 'x') from n"),
            json!([]),
        )
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    assert!(wide.ends_with("\"truncated\":true}"));
    assert!(wide.len() <= as_usize::QUERY_RESULT_MAX_BYTES + 64);
}

#[test]
fn a_statement_that_would_not_end_is_ended() {
    let folder = Folder::new("endless");
    let (path, _db) = folder.database("readings.db");
    let began = Instant::now();
    let endless =
        "with recursive n(i) as (select 1 union all select i + 1 from n) select max(i) from n";
    assert_eq!(ask(&path, endless)["error"], "timed_out");
    assert!(began.elapsed() < Duration::from_millis(QUERY_MAX_MS) * 2);
}

#[test]
fn a_program_that_writes_goes_on_and_its_last_commit_is_read() {
    for mode in ["wal", "delete"] {
        let folder = Folder::new(mode);
        let (path, db) = folder.database("readings.db");
        db.pragma_update(None, "journal_mode", mode).unwrap();
        let count = "select count(*) from reading";
        assert_eq!(ask(&path, count)["rows"], json!([[3]]), "{mode}");
        for n in 4..20 {
            db.execute("insert into reading (city) values (?)", params![n])
                .unwrap();
            assert_eq!(ask(&path, count)["rows"], json!([[n]]), "{mode}");
        }
        // What is not committed is not read, and in write-ahead mode stops
        // no read.
        db.execute_batch("begin immediate; delete from reading")
            .unwrap();
        assert_eq!(ask(&path, count)["rows"], json!([[19]]), "{mode}");
        db.execute_batch("rollback").unwrap();
    }
}

#[test]
fn a_database_its_program_holds_is_waited_for_and_then_said_to_be_held() {
    let folder = Folder::new("held");
    let (path, db) = folder.database("readings.db");
    db.execute_batch("begin exclusive; insert into reading (city) values ('Cairo')")
        .unwrap();
    let began = Instant::now();
    assert_eq!(ask(&path, "select * from reading")["error"], "locked");
    assert!(began.elapsed() >= Duration::from_millis(QUERY_BUSY_MS));
    db.execute_batch("commit").unwrap();
    assert_eq!(
        ask(&path, "select count(*) from reading")["rows"],
        json!([[4]])
    );
}

/// A rollback journal left by a program that ended in the middle of a
/// commit is only a writer's to play back.
#[test]
fn a_write_cut_short_is_left_to_its_program() {
    let folder = Folder::new("hot");
    let (path, db) = folder.database("readings.db");
    db.execute_batch(
        "pragma cache_size = 1; begin;
         with recursive n(i) as (select 1 union all select i + 1 from n where i < 5000)
         insert into reading (city) select printf('%.*c', 200, 'x') from n;",
    )
    .unwrap();
    // As a crash leaves them: the file half written, and its journal.
    let left = folder.file("left.db");
    std::fs::copy(&path, &left).unwrap();
    std::fs::copy(
        folder.file("readings.db-journal"),
        folder.file("left.db-journal"),
    )
    .unwrap();
    drop(db);
    let before = all(&folder.0);
    assert_eq!(
        ask(&left, "select 1 from reading")["error"],
        "needs_recovery"
    );
    assert_eq!(all(&folder.0), before);
}

#[test]
fn only_the_file_the_core_saw_is_read() {
    let folder = Folder::new("saw");
    let (path, _db) = folder.database("readings.db");
    let (other, _other) = folder.database("other.db");
    let asked = request(&path, "select 1", json!([]));
    std::fs::rename(&other, &path).unwrap();
    assert_eq!(answer(&asked)["error"], "replaced");
    std::fs::remove_file(&path).unwrap();
    assert_eq!(answer(&asked)["error"], "replaced");

    let (real, _real) = folder.database("real.db");
    let link = folder.file("link.db");
    symlink(&real, &link).unwrap();
    assert_eq!(ask(&link, "select 1")["error"], "replaced");
    // Nor one that says it is the link itself: SQLite follows none either.
    let mut asked = request(&real, "select 1", json!([]));
    asked["path"] = json!(link);
    assert_eq!(answer(&asked)["error"], "replaced");
    // A name SQLite would read as a URI is a name.
    let odd = folder.file("readings.db?immutable=1");
    std::fs::copy(&real, &odd).unwrap();
    assert_eq!(ask(&odd, "select 1")["rows"], json!([[1]]));
}

#[test]
fn a_file_that_is_no_database_says_so() {
    let folder = Folder::new("none");
    let path = folder.file("notes.db");
    std::fs::write(
        &path,
        "These are notes, and no database at all.".repeat(200),
    )
    .unwrap();
    assert_eq!(
        ask(&path, "select * from sqlite_schema")["error"],
        "not_a_database"
    );
}

#[test]
fn a_full_text_index_and_json_are_read() {
    let folder = Folder::new("fts");
    let (path, db) = folder.database("notes.db");
    db.execute_batch(
        "create virtual table note using fts5(body);
         insert into note (body) values ('rain in Rome'), ('snow in Oslo');",
    )
    .unwrap();
    assert_eq!(
        ask(&path, "select body from note where note match 'snow'")["rows"],
        json!([["snow in Oslo"]])
    );
    assert_eq!(
        ask(&path, "select value from json_each('[1,2]')")["rows"],
        json!([[1], [2]])
    );
}

#[test]
fn the_program_reads_its_request_and_writes_one_line() {
    let folder = Folder::new("program");
    let (path, _db) = folder.database("readings.db");
    let run = |input: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_artidir-query"))
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let asked = request(&path, "select count(*) as n from reading", json!([]));
    let out = run(&asked.to_string());
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "{\"columns\":[\"n\"],\"rows\":[[3]],\"truncated\":false}\n"
    );
    let out = run("{}");
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
}
