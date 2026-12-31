//! Params validation against `spec/schemas/api.v1.json`, embedded in the
//! generated module. The validator knows exactly the keywords the schema
//! uses (a test walks the schema to keep it so) and reports the first
//! failure with a JSON Pointer into the params.
//!
//! A value the schema types as a Ref that fails the Ref's pattern is
//! `invalid_ref`, not `invalid_params` (`spec/refs-and-storage.md` §2).

use super::api::API_V1;
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

/// The keywords the validator understands; `description` and `format`
/// change nothing.
#[cfg(test)]
pub(crate) const KEYWORDS: [&str; 19] = [
    "type",
    "enum",
    "const",
    "$ref",
    "oneOf",
    "allOf",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "minItems",
    "maxItems",
    "minimum",
    "maximum",
    "minLength",
    "maxLength",
    "pattern",
    "format",
    "description",
];

/// Why params failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Invalid {
    Params { pointer: String, message: String },
    Ref { pointer: String },
}

/// The parsed schema and its compiled patterns.
pub(crate) struct Schema {
    root: Value,
    patterns: HashMap<String, Regex>,
}

impl Schema {
    /// The embedded schema, parsed once. `None` only if the generated
    /// module is corrupt, which `cargo xtask check` prevents.
    pub(crate) fn embedded() -> Option<&'static Schema> {
        static SCHEMA: OnceLock<Option<Schema>> = OnceLock::new();
        SCHEMA.get_or_init(|| Schema::parse(API_V1)).as_ref()
    }

    pub(crate) fn parse(text: &str) -> Option<Schema> {
        let root: Value = serde_json::from_str(text).ok()?;
        let mut patterns = HashMap::new();
        let mut pending = vec![&root];
        while let Some(value) = pending.pop() {
            match value {
                Value::Object(map) => {
                    if let Some(Value::String(pattern)) = map.get("pattern") {
                        patterns.insert(pattern.clone(), Regex::new(pattern).ok()?);
                    }
                    pending.extend(map.values());
                }
                Value::Array(items) => pending.extend(items),
                _ => {}
            }
        }
        Some(Schema { root, patterns })
    }

    /// The params schema of a method.
    pub(crate) fn params(&self, method: &str) -> Option<&Value> {
        self.root.get("methods")?.get(method)?.get("params")
    }

    /// The names of a method's top-level params the schema types as Refs
    /// or lists of Refs, in the schema's order of alternatives.
    pub(crate) fn ref_params(&self, method: &str) -> Vec<(String, bool)> {
        let mut found = Vec::new();
        let Some(params) = self.params(method) else {
            return found;
        };
        let mut objects = vec![params];
        if let Some(Value::Array(alternatives)) = params.get("oneOf") {
            objects.extend(alternatives);
        }
        for object in objects {
            let Some(Value::Object(properties)) = object.get("properties") else {
                continue;
            };
            for (name, schema) in properties {
                if is_ref(schema) {
                    found.push((name.clone(), false));
                } else if schema.get("items").is_some_and(is_ref) {
                    found.push((name.clone(), true));
                }
            }
        }
        found
    }

    /// Checks `value` against the params schema of `method`.
    pub(crate) fn check(&self, method: &str, value: &Value) -> Result<(), Invalid> {
        let Some(schema) = self.params(method) else {
            return Err(params("", "no schema for this method"));
        };
        let mut pointer = String::new();
        self.validate(schema, value, &mut pointer)
    }

    fn def<'r>(&self, reference: &'r str) -> Option<(&'r str, &Value)> {
        let name = reference.strip_prefix("#/$defs/")?;
        Some((name, self.root.get("$defs")?.get(name)?))
    }

    fn validate(&self, schema: &Value, value: &Value, pointer: &mut String) -> Result<(), Invalid> {
        if let Some(Value::String(reference)) = schema.get("$ref") {
            let Some((name, def)) = self.def(reference) else {
                return Err(params(pointer, "the schema names an unknown definition"));
            };
            return match self.validate(def, value, pointer) {
                Err(_) if name == "Ref" && value.is_string() => Err(Invalid::Ref {
                    pointer: pointer.clone(),
                }),
                other => other,
            };
        }
        if let Some(Value::String(kind)) = schema.get("type")
            && !has_type(value, kind)
        {
            return Err(params(pointer, &format!("expected {kind}")));
        }
        if let Some(Value::Array(values)) = schema.get("enum")
            && !values.contains(value)
        {
            return Err(params(pointer, "not one of the allowed values"));
        }
        if let Some(constant) = schema.get("const")
            && constant != value
        {
            return Err(params(pointer, "not the required value"));
        }
        self.bounds(schema, value, pointer)?;
        if let Some(Value::Array(parts)) = schema.get("allOf") {
            for part in parts {
                self.validate(part, value, pointer)?;
            }
        }
        if let Some(Value::Array(alternatives)) = schema.get("oneOf") {
            self.one_of(alternatives, value, pointer)?;
        }
        if let Value::Object(members) = value {
            self.object(schema, members, pointer)?;
        }
        if let (Some(items), Value::Array(values)) = (schema.get("items"), value) {
            for (i, item) in values.iter().enumerate() {
                let length = pointer.len();
                pointer.push_str(&format!("/{i}"));
                self.validate(items, item, pointer)?;
                pointer.truncate(length);
            }
        }
        Ok(())
    }

    fn one_of(&self, alternatives: &[Value], value: &Value, pointer: &str) -> Result<(), Invalid> {
        let mut matched = 0;
        let mut ref_error = None;
        for alternative in alternatives {
            let mut inner = pointer.to_owned();
            match self.validate(alternative, value, &mut inner) {
                Ok(()) => matched += 1,
                Err(error @ Invalid::Ref { .. }) => ref_error = Some(error),
                Err(_) => {}
            }
        }
        match (matched, ref_error) {
            (1, _) => Ok(()),
            (0, Some(error)) => Err(error),
            (0, None) => Err(params(pointer, "matches none of the alternatives")),
            _ => Err(params(pointer, "matches more than one alternative")),
        }
    }

    fn object(
        &self,
        schema: &Value,
        members: &Map<String, Value>,
        pointer: &mut String,
    ) -> Result<(), Invalid> {
        if let Some(Value::Array(required)) = schema.get("required") {
            for name in required.iter().filter_map(Value::as_str) {
                if !members.contains_key(name) {
                    return Err(params(&format!("{pointer}/{}", escape(name)), "missing"));
                }
            }
        }
        let properties = schema.get("properties").and_then(Value::as_object);
        for (name, member) in members {
            let length = pointer.len();
            pointer.push('/');
            pointer.push_str(&escape(name));
            match (
                properties.and_then(|p| p.get(name)),
                schema.get("additionalProperties"),
            ) {
                (Some(property), _) => self.validate(property, member, pointer)?,
                (None, Some(Value::Bool(false))) => {
                    return Err(params(pointer, "not allowed here"));
                }
                (None, Some(extra @ Value::Object(_))) => self.validate(extra, member, pointer)?,
                (None, _) => {}
            }
            pointer.truncate(length);
        }
        Ok(())
    }

    fn bounds(&self, schema: &Value, value: &Value, pointer: &str) -> Result<(), Invalid> {
        let number = |key: &str| schema.get(key).and_then(Value::as_f64);
        let count = |key: &str| schema.get(key).and_then(Value::as_u64);
        if let Some(n) = value.as_f64() {
            if number("minimum").is_some_and(|min| n < min) {
                return Err(params(pointer, "below the minimum"));
            }
            if number("maximum").is_some_and(|max| n > max) {
                return Err(params(pointer, "above the maximum"));
            }
        }
        if let Value::String(text) = value {
            let length = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
            if count("minLength").is_some_and(|min| length < min) {
                return Err(params(pointer, "too short"));
            }
            if count("maxLength").is_some_and(|max| length > max) {
                return Err(params(pointer, "too long"));
            }
            if let Some(Value::String(pattern)) = schema.get("pattern") {
                let matches = self
                    .patterns
                    .get(pattern)
                    .is_some_and(|regex| regex.is_match(text));
                if !matches {
                    return Err(params(pointer, "does not match its pattern"));
                }
            }
        }
        if let Value::Array(items) = value {
            let length = u64::try_from(items.len()).unwrap_or(u64::MAX);
            if count("minItems").is_some_and(|min| length < min) {
                return Err(params(pointer, "too few items"));
            }
            if count("maxItems").is_some_and(|max| length > max) {
                return Err(params(pointer, "too many items"));
            }
        }
        Ok(())
    }
}

fn params(pointer: &str, message: &str) -> Invalid {
    Invalid::Params {
        pointer: pointer.to_owned(),
        message: message.to_owned(),
    }
}

fn is_ref(schema: &Value) -> bool {
    schema.get("$ref").and_then(Value::as_str) == Some("#/$defs/Ref")
}

/// JSON Schema types: an integer is a number without a fraction.
fn has_type(value: &Value, kind: &str) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        "integer" => {
            value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|n| n.fract() == 0.0)
        }
        _ => false,
    }
}

/// A JSON Pointer reference token (RFC 6901).
fn escape(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

#[cfg(test)]
mod tests;
