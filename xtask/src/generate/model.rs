//! The model of `spec/schemas/api.v1.json` that both generators write
//! from: its named types, methods, notifications, and errors, and the
//! names each language derives from a JSON name.
//!
//! Every top-level type a client declares has one name: a def, a type made
//! from a member, a method's params or result, a notification's params, a
//! method's own Swift type, and the types the Swift client declares itself.
//! A name two of them would take is an error that names both, each by where
//! the schema makes it.

use super::SCHEMA;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};

/// The top-level types the Swift client declares beside the schema's, and
/// what each one is.
const CLIENT_TYPES: [(&str, &str); 4] = [
    ("APIMethod", "the Swift client's protocol APIMethod"),
    ("APINotification", "the Swift client's APINotification"),
    ("ErrorReason", "the error table's ErrorReason"),
    ("JSONValue", "clients/swift/JSONValue.swift"),
];

/// A field's or an alias's type.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    Str,
    Int,
    UInt,
    Num,
    Bool,
    Named(String),
    Array(Box<Ty>),
    /// An object whose values all have one type.
    Map(Box<Ty>),
    /// An object with no declared shape.
    Object,
    /// A boolean or one of a few words: `oneOf` of `{"type": "boolean"}`
    /// and string `const`s, as a grant that is `true` or `"propose"`.
    Choice,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub json: String,
    pub ty: Ty,
    pub required: bool,
    pub doc: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Def {
    Alias {
        name: String,
        doc: String,
        ty: Ty,
    },
    Enum {
        name: String,
        doc: String,
        values: Vec<String>,
    },
    Struct {
        name: String,
        doc: String,
        fields: Vec<Field>,
    },
}

impl Def {
    fn name(&self) -> &str {
        match self {
            Def::Alias { name, .. } | Def::Enum { name, .. } | Def::Struct { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Method {
    pub name: String,
    /// `None`, an op name, or `per-tool`.
    pub op: Option<String>,
    pub principals: Vec<String>,
    pub params: String,
    pub result: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub api_version: i64,
    pub defs: Vec<Def>,
    pub methods: Vec<Method>,
    /// Notification name and its params type.
    pub notifications: Vec<(String, String)>,
    pub errors: Vec<(String, i64)>,
}

impl Model {
    pub fn from_schema(text: &str) -> Result<Model, String> {
        let schema: Value = serde_json::from_str(text).map_err(|e| format!("{SCHEMA}: {e}"))?;
        let raw_defs = object(&schema, "$defs")?;
        let mut builder = Builder {
            raw_defs,
            defs: Vec::new(),
            names: HashMap::new(),
        };
        for (name, what) in CLIENT_TYPES {
            builder.claim(name, what)?;
        }
        for (name, def) in raw_defs {
            let doc = description(def)
                .unwrap_or_else(|| format!("`{name}` in `spec/schemas/api.v1.json`."));
            builder.named(name, def, doc, &pointer("#/$defs", name))?;
        }
        let mut methods = Vec::new();
        for (name, method) in object(&schema, "methods")? {
            let base = pascal(name);
            let at = pointer("#/methods", name);
            // The Swift client declares each method as a type of this name.
            builder.claim(&base, &format!("the method {at}"))?;
            let params = builder.named(
                &format!("{base}Params"),
                member(method, "params")?,
                format!("Params of `{name}`."),
                &format!("{at}/params"),
            )?;
            let result = builder.named(
                &format!("{base}Result"),
                member(method, "result")?,
                format!("Result of `{name}`."),
                &format!("{at}/result"),
            )?;
            let op = method
                .get("op")
                .filter(|op| !op.is_null())
                .map(|op| op.as_str().map(str::to_owned).ok_or(format!("{name}: op")))
                .transpose()?;
            let principals = member(method, "principals")?
                .as_array()
                .ok_or(format!("{name}: principals"))?
                .iter()
                .map(|p| {
                    p.as_str()
                        .map(str::to_owned)
                        .ok_or(format!("{name}: principal"))
                })
                .collect::<Result<_, _>>()?;
            methods.push(Method {
                name: name.clone(),
                op,
                principals,
                params,
                result,
            });
        }
        let mut notifications = Vec::new();
        for (name, note) in object(&schema, "notifications")? {
            let params = builder.named(
                &format!("{}Params", pascal(name)),
                member(note, "params")?,
                format!("Params of the notification `{name}`."),
                &format!("{}/params", pointer("#/notifications", name)),
            )?;
            notifications.push((name.clone(), params));
        }
        let errors = object(&schema, "errors")?
            .iter()
            .map(|(name, code)| {
                code.as_i64()
                    .map(|code| (name.clone(), code))
                    .ok_or(format!("errors: {name}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let api_version = member(&schema, "apiVersion")?
            .as_i64()
            .ok_or("apiVersion")?;
        Ok(Model {
            api_version,
            defs: builder.defs,
            methods,
            notifications,
            errors,
        })
    }
}

/// A property's key, its schema, and where it sits.
type Property = (String, Value, String);

struct Builder<'s> {
    raw_defs: &'s Map<String, Value>,
    defs: Vec<Def>,
    /// Each top-level type's name, and what declares it: a JSON pointer
    /// into the schema, or one of `CLIENT_TYPES`.
    names: HashMap<String, String>,
}

impl Builder<'_> {
    /// Takes `name` for `source`; a name already taken is an error that
    /// names both.
    fn claim(&mut self, name: &str, source: &str) -> Result<(), String> {
        if let Some(first) = self.names.get(name) {
            return Err(format!(
                "two generated types would be named {name}: one from {first}, one from {source}"
            ));
        }
        self.names.insert(name.to_owned(), source.to_owned());
        Ok(())
    }

    /// A type made at `at`, a JSON pointer into the schema.
    fn define(&mut self, def: Def, at: &str) -> Result<(), String> {
        self.claim(def.name(), at)?;
        self.defs.push(def);
        Ok(())
    }

    /// A schema that becomes a named type: a struct or enum of that name,
    /// or an alias when it is a scalar or has no shape.
    fn named(
        &mut self,
        name: &str,
        schema: &Value,
        doc: String,
        at: &str,
    ) -> Result<String, String> {
        match self.ty(schema, name, &doc, at)? {
            Ty::Named(named) if named == name => {}
            ty => self.define(
                Def::Alias {
                    name: name.to_owned(),
                    doc,
                    ty,
                },
                at,
            )?,
        }
        Ok(name.to_owned())
    }

    /// The type of `schema`, which sits at `at` in the schema; a type it
    /// makes is named `hint`.
    fn ty(&mut self, schema: &Value, hint: &str, doc: &str, at: &str) -> Result<Ty, String> {
        if let Some(target) = schema.get("$ref") {
            return Ok(Ty::Named(def_name(target)?));
        }
        if let Some(values) = schema.get("enum") {
            let values = values
                .as_array()
                .ok_or(format!("{hint}: enum"))?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .ok_or(format!("{hint}: enum value"))
                })
                .collect::<Result<_, _>>()?;
            self.define(
                Def::Enum {
                    name: hint.to_owned(),
                    doc: doc.to_owned(),
                    values,
                },
                at,
            )?;
            return Ok(Ty::Named(hint.to_owned()));
        }
        if let Some(constant) = schema.get("const") {
            return match constant {
                Value::Number(n) if n.is_i64() => Ok(Ty::Int),
                Value::String(_) => Ok(Ty::Str),
                _ => Err(format!("{hint}: const")),
            };
        }
        if schema.get("allOf").is_some() {
            return self.structure(schema, hint, doc, at);
        }
        if let Some(alternatives) = schema.get("oneOf") {
            if schema.get("type").and_then(Value::as_str) == Some("object") {
                return self.structure(schema, hint, doc, at);
            }
            if is_choice(alternatives) {
                return Ok(Ty::Choice);
            }
            return match nullable(alternatives) {
                Some((i, inner)) => self.ty(inner, hint, doc, &format!("{at}/oneOf/{i}")),
                None => Err(format!("{hint}: oneOf that is not a type or null")),
            };
        }
        match schema.get("type").and_then(Value::as_str) {
            Some("string") => Ok(Ty::Str),
            Some("integer") => {
                let natural = schema
                    .get("minimum")
                    .and_then(Value::as_i64)
                    .is_some_and(|m| m >= 0);
                Ok(if natural { Ty::UInt } else { Ty::Int })
            }
            Some("number") => Ok(Ty::Num),
            Some("boolean") => Ok(Ty::Bool),
            Some("array") => {
                let items = member(schema, "items")?;
                let item_hint = singular(hint);
                Ok(Ty::Array(Box::new(self.ty(
                    items,
                    &item_hint,
                    &format!("One of `{hint}`."),
                    &format!("{at}/items"),
                )?)))
            }
            Some("object") => {
                if schema.get("properties").is_some() {
                    self.structure(schema, hint, doc, at)
                } else if let Some(values) = schema.get("additionalProperties") {
                    Ok(Ty::Map(Box::new(self.ty(
                        values,
                        &format!("{hint}Value"),
                        doc,
                        &format!("{at}/additionalProperties"),
                    )?)))
                } else {
                    Ok(Ty::Object)
                }
            }
            other => Err(format!("{hint}: unsupported type {other:?}")),
        }
    }

    /// A struct from an object, its `oneOf` property sets (all optional),
    /// or the objects of an `allOf` merged.
    fn structure(&mut self, schema: &Value, name: &str, doc: &str, at: &str) -> Result<Ty, String> {
        let mut properties: Vec<Property> = Vec::new();
        let mut required: BTreeSet<String> = BTreeSet::new();
        self.collect(schema, name, at, &mut properties, &mut required, true)?;
        properties.sort_by(|a, b| a.0.cmp(&b.0));
        let mut fields = Vec::new();
        for (key, property, property_at) in properties {
            let hint = format!("{name}{}", pascal(&key));
            let property_doc = description(&property);
            let doc = property_doc
                .clone()
                .unwrap_or_else(|| format!("`{key}` of `{name}`."));
            let is_nullable = property.get("oneOf").and_then(nullable).is_some();
            fields.push(Field {
                ty: self.ty(&property, &hint, &doc, &property_at)?,
                required: required.contains(&key) && !is_nullable,
                json: key,
                doc: property_doc,
            });
        }
        self.define(
            Def::Struct {
                name: name.to_owned(),
                doc: doc.to_owned(),
                fields,
            },
            at,
        )?;
        Ok(Ty::Named(name.to_owned()))
    }

    /// The properties of `schema`, at `at`, each with where it sits.
    fn collect(
        &self,
        schema: &Value,
        name: &str,
        at: &str,
        properties: &mut Vec<Property>,
        required: &mut BTreeSet<String>,
        binding: bool,
    ) -> Result<(), String> {
        if let Some(target) = schema.get("$ref") {
            let target = def_name(target)?;
            let def = self
                .raw_defs
                .get(&target)
                .ok_or(format!("{name}: unknown $ref"))?;
            let at = pointer("#/$defs", &target);
            return self.collect(def, name, &at, properties, required, binding);
        }
        if let Some(parts) = schema.get("allOf").and_then(Value::as_array) {
            for (i, part) in parts.iter().enumerate() {
                let at = format!("{at}/allOf/{i}");
                self.collect(part, name, &at, properties, required, binding)?;
            }
        }
        if let Some(alternatives) = schema.get("oneOf").and_then(Value::as_array) {
            for (i, alternative) in alternatives.iter().enumerate() {
                let at = format!("{at}/oneOf/{i}");
                self.collect(alternative, name, &at, properties, required, false)?;
            }
        }
        if let Some(own) = schema.get("properties").and_then(Value::as_object) {
            for (key, property) in own {
                if properties.iter().any(|(k, _, _)| k == key) {
                    return Err(format!("{name}: `{key}` declared twice"));
                }
                let property_at = pointer(&format!("{at}/properties"), key);
                properties.push((key.clone(), property.clone(), property_at));
            }
        }
        if binding {
            for key in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                required.insert(key.to_owned());
            }
        }
        Ok(())
    }
}

fn object<'v>(value: &'v Value, key: &str) -> Result<&'v Map<String, Value>, String> {
    member(value, key)?
        .as_object()
        .ok_or(format!("`{key}` is not an object"))
}

fn member<'v>(value: &'v Value, key: &str) -> Result<&'v Value, String> {
    value.get(key).ok_or(format!("missing `{key}`"))
}

fn description(schema: &Value) -> Option<String> {
    schema
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn def_name(target: &Value) -> Result<String, String> {
    target
        .as_str()
        .and_then(|t| t.strip_prefix("#/$defs/"))
        .map(str::to_owned)
        .ok_or(format!("unsupported $ref {target}"))
}

/// The one non-null alternative of `[T, {"type": "null"}]`, and its index.
fn nullable(alternatives: &Value) -> Option<(usize, &Value)> {
    let alternatives = alternatives.as_array()?;
    let is_null = |v: &&Value| v.get("type").and_then(Value::as_str) == Some("null");
    if alternatives.len() != 2 || alternatives.iter().filter(is_null).count() != 1 {
        return None;
    }
    alternatives.iter().enumerate().find(|(_, v)| !is_null(v))
}

/// Whether `alternatives` is `[{"type": "boolean"}, {"const": "<word>"}, …]`:
/// one boolean and at least one string constant, nothing else.
fn is_choice(alternatives: &Value) -> bool {
    let Some(alternatives) = alternatives.as_array() else {
        return false;
    };
    let boolean = |v: &Value| {
        v.as_object().is_some_and(|o| {
            o.len() == 1 && o.get("type").and_then(Value::as_str) == Some("boolean")
        })
    };
    let word = |v: &Value| {
        v.as_object()
            .is_some_and(|o| o.len() == 1 && o.get("const").is_some_and(Value::is_string))
    };
    alternatives.iter().filter(|v| boolean(v)).count() == 1
        && alternatives.iter().filter(|v| word(v)).count() + 1 == alternatives.len()
        && alternatives.len() > 1
}

/// The JSON pointer of `token` below `base` (RFC 6901 escapes `~` and `/`).
fn pointer(base: &str, token: &str) -> String {
    format!("{base}/{}", token.replace('~', "~0").replace('/', "~1"))
}

/// `file.read` → `FileRead`, `not_needed` → `NotNeeded`, `fileKind` →
/// `FileKind`.
pub fn pascal(text: &str) -> String {
    let mut out = String::new();
    let mut upper = true;
    for c in text.chars() {
        if matches!(c, '.' | '_' | '-' | ' ') {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// `NotNeeded` → `notNeeded`.
pub fn camel(text: &str) -> String {
    let pascal = pascal(text);
    let mut chars = pascal.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `baseRevision` → `base_revision`.
pub fn snake(text: &str) -> String {
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else if matches!(c, '.' | '-' | ' ') {
            out.push('_');
        } else {
            out.push(c);
        }
    }
    out
}

/// The name of one item of a list type: `…Entries` → `…Entry`,
/// `…Apps` → `…App`, otherwise `…Item`.
pub fn singular(name: &str) -> String {
    if let Some(stem) = name.strip_suffix("ies") {
        format!("{stem}y")
    } else if let Some(stem) = name.strip_suffix('s').filter(|s| !s.ends_with('s')) {
        stem.to_owned()
    } else {
        format!("{name}Item")
    }
}

#[cfg(test)]
mod tests {
    use super::{Def, Field, Model, Ty, camel, pascal, singular, snake};
    use crate::generate::tests::model;

    fn def<'m>(model: &'m Model, name: &str) -> &'m Def {
        model
            .defs
            .iter()
            .find(|d| match d {
                Def::Alias { name: n, .. }
                | Def::Enum { name: n, .. }
                | Def::Struct { name: n, .. } => n == name,
            })
            .unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn names_follow_each_language() {
        assert_eq!(pascal("file.read"), "FileRead");
        assert_eq!(pascal("not_needed"), "NotNeeded");
        assert_eq!(pascal("fileKind"), "FileKind");
        assert_eq!(pascal("watch.invalidated"), "WatchInvalidated");
        assert_eq!(camel("not_needed"), "notNeeded");
        assert_eq!(camel("watch.invalidated"), "watchInvalidated");
        assert_eq!(snake("baseRevision"), "base_revision");
        assert_eq!(snake("ref"), "ref");
        assert_eq!(
            singular("HistoryListResultEntries"),
            "HistoryListResultEntry"
        );
        assert_eq!(singular("AgentsApps"), "AgentsApp");
        assert_eq!(singular("ContractNetworkHosts"), "ContractNetworkHost");
        assert_eq!(singular("Access"), "AccessItem");
        assert_eq!(singular("Limit"), "LimitItem");
    }

    #[test]
    fn the_model_covers_every_construct_the_schema_uses() {
        let m = model();
        assert_eq!(m.api_version, 1);
        assert!(matches!(def(&m, "Ref"), Def::Alias { ty: Ty::Str, .. }));
        assert_eq!(
            def(&m, "Mode"),
            &Def::Enum {
                name: "Mode".into(),
                doc: "`Mode` in `spec/schemas/api.v1.json`.".into(),
                values: vec!["utf8".into(), "not_needed".into()],
            }
        );
        let Def::Struct { fields, .. } = def(&m, "AGetParams") else {
            panic!("params")
        };
        let field = |name: &str| fields.iter().find(|f| f.json == name).unwrap();
        assert_eq!(
            field("ref"),
            &Field {
                json: "ref".into(),
                ty: Ty::Named("Ref".into()),
                required: true,
                doc: None
            }
        );
        assert!(!field("baseRevision").required, "nullable is optional");
        assert_eq!(field("baseRevision").ty, Ty::Str);
        assert_eq!(field("limits").ty, Ty::Map(Box::new(Ty::Int)));
        assert_eq!(field("extra").ty, Ty::Object);
        // A boolean or a word is a choice, any JSON value in each client.
        assert_eq!(field("grant").ty, Ty::Choice);
        // allOf merges the referenced object with its extras.
        let Def::Struct { fields, .. } = def(&m, "AGetResultEntry") else {
            panic!("entry")
        };
        let names: Vec<&str> = fields.iter().map(|f| f.json.as_str()).collect();
        assert_eq!(names, ["by", "fileKind", "match", "ref", "score"]);
        assert!(fields.iter().any(|f| f.json == "ref" && f.required));
        assert!(matches!(def(&m, "AGetResultEntryMatch"), Def::Enum { .. }));
        // Alternative property sets become optional fields of one struct.
        let Def::Struct { fields, .. } = def(&m, "BCallParams") else {
            panic!("b")
        };
        assert!(fields.iter().all(|f| !f.required));
        assert!(matches!(
            def(&m, "BCallResult"),
            Def::Alias { ty: Ty::Object, .. }
        ));
        assert_eq!(m.methods[1].op.as_deref(), Some("per-tool"));
        assert_eq!(m.methods[2].op, None, "a null op is no op");
        assert_eq!(
            m.notifications,
            [("c.changed".to_owned(), "CChangedParams".to_owned())]
        );
        assert_eq!(m.errors, [("conflict".to_owned(), -32010)]);
    }

    #[test]
    fn what_the_generator_cannot_express_is_an_error() {
        for bad in [
            r##"{"apiVersion":1,"$defs":{"X":{"type":"tuple"}},"methods":{},"notifications":{},"errors":{}}"##,
            r##"{"apiVersion":1,"$defs":{"X":{"oneOf":[{"type":"string"},{"type":"integer"}]}},"methods":{},"notifications":{},"errors":{}}"##,
            r##"{"apiVersion":1,"$defs":{"X":{"oneOf":[{"type":"boolean"},{"type":"boolean"}]}},"methods":{},"notifications":{},"errors":{}}"##,
            r##"{"apiVersion":1,"$defs":{"X":{"oneOf":[{"type":"boolean"},{"const":1}]}},"methods":{},"notifications":{},"errors":{}}"##,
            r##"{"apiVersion":1,"$defs":{"X":{"$ref":"#/elsewhere"}},"methods":{},"notifications":{},"errors":{}}"##,
            r##"{"apiVersion":1,"$defs":{"XParams":{"type":"object","properties":{}}},"methods":{"x":{"principals":[],"params":{"type":"object","properties":{}},"result":{"type":"object","properties":{}}}},"notifications":{},"errors":{}}"##,
        ] {
            assert!(Model::from_schema(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_name_two_types_would_take_is_an_error_that_names_both() {
        let schema = |defs: &str, methods: &str| {
            format!(
                r#"{{"apiVersion":1,"$defs":{{{defs}}},"methods":{{{methods}}},"notifications":{{}},"errors":{{}}}}"#
            )
        };
        let method = |name: &str| {
            format!(
                r#""{name}":{{"principals":[],"params":{{"type":"object","properties":{{}}}},"result":{{"type":"object","properties":{{}}}}}}"#
            )
        };
        let error = |name: &str, first: &str, second: &str| {
            format!(
                "two generated types would be named {name}: one from {first}, one from {second}"
            )
        };
        for (defs, methods, expected) in [
            // A def and a method's own Swift type: `$defs.WaitingAnswer`
            // and `waiting.answer`, which swiftc refused as ambiguous.
            (
                r#""WaitingAnswer":{"type":"object","properties":{}}"#.to_owned(),
                method("waiting.answer"),
                error(
                    "WaitingAnswer",
                    "#/$defs/WaitingAnswer",
                    "the method #/methods/waiting.answer",
                ),
            ),
            // A def and an enum made from another def's member.
            (
                r#""Item":{"type":"object","properties":{"kind":{"enum":["a"]}}},"ItemKind":{"type":"string"}"#.to_owned(),
                String::new(),
                error("ItemKind", "#/$defs/Item/properties/kind", "#/$defs/ItemKind"),
            ),
            // A def and a method's params.
            (
                r#""XGoParams":{"type":"object","properties":{}}"#.to_owned(),
                method("x.go"),
                error("XGoParams", "#/$defs/XGoParams", "#/methods/x.go/params"),
            ),
            // A def and a method's result.
            (
                r#""YGoResult":{"type":"object","properties":{}}"#.to_owned(),
                method("y.go"),
                error("YGoResult", "#/$defs/YGoResult", "#/methods/y.go/result"),
            ),
            // Two methods whose names make one type.
            (
                String::new(),
                format!("{},{}", method("file.read"), method("file_read")),
                error(
                    "FileRead",
                    "the method #/methods/file.read",
                    "the method #/methods/file_read",
                ),
            ),
            // A def and a type the Swift client declares itself.
            (
                r#""ErrorReason":{"type":"string"}"#.to_owned(),
                String::new(),
                error(
                    "ErrorReason",
                    "the error table's ErrorReason",
                    "#/$defs/ErrorReason",
                ),
            ),
        ] {
            let text = schema(&defs, &methods);
            assert_eq!(Model::from_schema(&text).unwrap_err(), expected, "{text}");
        }
    }

    #[test]
    fn a_type_made_inside_a_list_or_a_nullable_is_named_by_where_it_sits() {
        let text = r##"{"apiVersion":1,"$defs":{
            "A":{"type":"object","properties":{"rows":{"oneOf":[{"type":"null"},{"type":"array","items":{"type":"object","properties":{"kind":{"enum":["a"]}}}}]}}},
            "ARowKind":{"type":"string"}},
          "methods":{},"notifications":{},"errors":{}}"##;
        assert_eq!(
            Model::from_schema(text).unwrap_err(),
            "two generated types would be named ARowKind: one from #/$defs/A/properties/rows/oneOf/1/items/properties/kind, one from #/$defs/ARowKind"
        );
    }
}
