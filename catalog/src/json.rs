use std::{collections::HashMap, fmt, path::Path};

use serde::de::{Deserialize, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::tree::{Node, flatten};

pub const EXTENSIONS: &[&str] = &["json"];

pub fn load(path: &Path) -> Result<HashMap<String, String>, String> {
    let content =
        std::fs::read_to_string(path).map_err(|e| format!("Failed to read file: {}", e))?;
    parse(&content)
}

pub(crate) fn parse(content: &str) -> Result<HashMap<String, String>, String> {
    let UniqueMembers(value) =
        serde_json::from_str(content).map_err(|e| format!("JSON parse error: {}", e))?;
    match node("", value)? {
        Node::Map(entries) => flatten(entries),
        Node::Text(_) => Err("JSON parse error: expected an object at the top level".to_string()),
    }
}

/// A JSON value that rejects a member given twice in one object. `Value` keeps
/// only the last one. A value that is not a string or an object becomes `null`,
/// which `node` rejects.
struct UniqueMembers(Value);

impl<'de> Deserialize<'de> for UniqueMembers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueVisitor).map(Self)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_string<E: Error>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut members: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some((key, UniqueMembers(value))) = members.next_entry::<String, _>()? {
            if object.contains_key(&key) {
                return Err(A::Error::custom(format!("duplicate key {key:?}")));
            }
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut elements: A) -> Result<Value, A::Error> {
        while elements.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Value::Null)
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_i64<E: Error>(self, _: i64) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_u64<E: Error>(self, _: u64) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_f64<E: Error>(self, _: f64) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
}

fn node(key: &str, value: Value) -> Result<Node, String> {
    match value {
        Value::String(value) => Ok(Node::Text(value)),
        Value::Object(entries) => entries
            .into_iter()
            .map(|(child, value)| {
                let path = if key.is_empty() {
                    child.clone()
                } else {
                    format!("{}.{}", key, child)
                };
                node(&path, value).map(|node| (child, node))
            })
            .collect::<Result<_, _>>()
            .map(Node::Map),
        _ => Err(format!(
            "JSON parse error: expected a string or an object for key {:?}",
            key
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flat_object() {
        let translations = parse(r#"{"greeting": "Hello", "menu.open": "Open"}"#).unwrap();
        assert_eq!(translations["greeting"], "Hello");
        assert_eq!(translations["menu.open"], "Open");
    }

    #[test]
    fn flattens_nested_objects() {
        let translations =
            parse(r#"{"menu": {"open": "Open", "settings": {"title": "Settings"}}}"#).unwrap();
        assert_eq!(translations["menu.open"], "Open");
        assert_eq!(translations["menu.settings.title"], "Settings");
    }

    #[test]
    fn rejects_a_member_given_twice() {
        let error = parse(r#"{"menu": {"open": "Open", "open": "Load"}}"#)
            .err()
            .unwrap();
        assert!(
            error.contains("duplicate key \"open\" at line 1"),
            "{error}"
        );
        assert!(parse(r#"{"menu": {"open": "a"}, "menu": {"close": "b"}}"#).is_err());
    }

    #[test]
    fn rejects_non_string_values() {
        for value in ["3", "-3", "0.5", "true", "null", r#"["a", {}]"#] {
            assert_eq!(
                parse(&format!(r#"{{"menu": {{"count": {value}}}}}"#))
                    .err()
                    .unwrap(),
                "JSON parse error: expected a string or an object for key \"menu.count\"",
                "{value}"
            );
        }
        let error = parse(r#"{"menu": {"count": tree}}"#).err().unwrap();
        assert!(error.starts_with("JSON parse error: expected"), "{error}");
    }

    #[test]
    fn rejects_top_level_array() {
        assert!(parse(r#"["a"]"#).is_err());
    }
}
