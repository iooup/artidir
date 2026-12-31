//! The bindings: for each key the user named, its host, the header's form
//! it is sent in, the headers a caller may set beside `Content-Type` and
//! `Accept`, and the store that keeps it. A binding holds no part of the
//! key. They are kept in `bindings.json` in the program's folder, replaced
//! whole on each change.

use crate::folder::Folder;
use crate::grammar::{self, HeaderForm};
use crate::limits::{ALLOW_MAX, FILE_MAX_BYTES, KEYS_MAX};
use crate::problem::Problem;
use crate::store::Store;
use serde_json::{Value, json};

/// The file.
pub const FILE: &str = "bindings.json";
const VERSION: u64 = 1;

/// One key the user named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub name: String,
    pub host: String,
    pub form: HeaderForm,
    /// The headers a caller may set, beside `Content-Type` and `Accept`.
    pub allow: Vec<String>,
    pub store: Store,
}

/// What a binding lets a caller set, beside `Content-Type` and `Accept`:
/// each a header's name, none that steers the request or is the bound
/// header, and each once.
pub fn check_allow(allow: &[String], form: &HeaderForm) -> Result<(), String> {
    if allow.len() > ALLOW_MAX {
        return Err(format!(
            "a binding lets a caller set at most {ALLOW_MAX} headers"
        ));
    }
    for (n, name) in allow.iter().enumerate() {
        if !grammar::is_header_name(name) {
            return Err(format!(
                "`{}` is not a header's name",
                crate::text::shown(name, 80)
            ));
        }
        if let Some(why) = grammar::refused_header(name) {
            return Err(format!("a caller may not be let set {name}: {why}"));
        }
        if name.eq_ignore_ascii_case(&form.name) {
            return Err(format!(
                "{name} is the header the key is sent in: no caller sets it"
            ));
        }
        if allow[..n].iter().any(|a| a.eq_ignore_ascii_case(name)) {
            return Err(format!("{name} is named twice"));
        }
    }
    Ok(())
}

fn entry(value: &Value) -> Result<Binding, String> {
    let text = |key: &str| {
        value[key]
            .as_str()
            .ok_or_else(|| format!("its `{key}` is not text"))
    };
    let name = text("name")?.to_owned();
    let host = text("host")?.to_owned();
    if !grammar::is_name(&name) {
        return Err("its name is not a key's name".into());
    }
    if !grammar::is_host(&host) {
        return Err("its host is not a host".into());
    }
    let form = HeaderForm::parse(text("header")?)?;
    let allow: Vec<String> = value["allow"]
        .as_array()
        .ok_or("its `allow` is not a list")?
        .iter()
        .map(|a| {
            a.as_str()
                .map(str::to_owned)
                .ok_or("an `allow` entry is not text")
        })
        .collect::<Result<_, _>>()?;
    check_allow(&allow, &form)?;
    let store = Store::of(text("store")?).ok_or("its store is not one artidir-keys knows")?;
    Ok(Binding {
        name,
        host,
        form,
        allow,
        store,
    })
}

impl Binding {
    pub fn json(&self) -> Value {
        json!({
            "name": self.name,
            "host": self.host,
            "header": self.form.text(),
            "allow": self.allow,
            "store": self.store.code(),
        })
    }
}

/// The bindings as read: each entry, or why it cannot be used, with the
/// entry as the file holds it, so a change keeps what it does not touch.
#[derive(Default)]
pub struct Bindings {
    pub entries: Vec<Result<Binding, (String, String)>>,
    pub raw: Vec<Value>,
}

impl Bindings {
    /// The binding named `name`: `None` when there is none.
    pub fn find(&self, name: &str) -> Option<Result<&Binding, Problem>> {
        let mut found = self.entries.iter().filter(|e| match e {
            Ok(b) => b.name == name,
            Err((n, _)) => n == name,
        });
        let first = found.next()?;
        if found.next().is_some() {
            return Some(Err(Problem::refused(
                "binding_invalid",
                format!("{name} is bound twice in {FILE}: remove it and add it again"),
            )));
        }
        Some(match first {
            Ok(binding) => Ok(binding),
            Err((_, why)) => Err(Problem::refused(
                "binding_invalid",
                format!("the binding of {name} in {FILE} is not as artidir-keys writes one: {why}"),
            )),
        })
    }

    pub fn valid(&self) -> impl Iterator<Item = &Binding> {
        self.entries.iter().filter_map(|e| e.as_ref().ok())
    }
}

/// The bindings in `folder`; none when there is no folder or no file.
pub fn read(folder: Option<&Folder>) -> Result<Bindings, Problem> {
    let Some(folder) = folder else {
        return Ok(Bindings::default());
    };
    let Some(bytes) = folder.read(FILE, FILE_MAX_BYTES)? else {
        return Ok(Bindings::default());
    };
    let invalid = |why: &str| {
        Problem::refused(
            "bindings_invalid",
            format!(
                "{} is not as artidir-keys writes it: {why}",
                crate::text::shown(&folder.path.join(FILE).to_string_lossy(), 400)
            ),
        )
    };
    let value: Value =
        serde_json::from_slice(bytes.as_bytes()).map_err(|_| invalid("it is not JSON"))?;
    if value["version"].as_u64() != Some(VERSION) {
        return Err(invalid("its version is not 1"));
    }
    let list = value["keys"]
        .as_array()
        .ok_or_else(|| invalid("its `keys` is not a list"))?;
    if list.len() > KEYS_MAX {
        return Err(invalid("it names more keys than artidir-keys keeps"));
    }
    let entries = list
        .iter()
        .map(|v| entry(v).map_err(|why| (v["name"].as_str().unwrap_or_default().to_owned(), why)))
        .collect();
    Ok(Bindings {
        entries,
        raw: list.clone(),
    })
}

/// Writes `keys`, entries as the file holds them, as the bindings, whole.
pub fn write(folder: &Folder, keys: Vec<Value>) -> Result<(), Problem> {
    let text = serde_json::to_string_pretty(&json!({ "version": VERSION, "keys": keys }))
        .map_err(|e| Problem::cannot("file_unwritable", e.to_string()))?
        + "\n";
    folder.replace(FILE, text.as_bytes())
}
