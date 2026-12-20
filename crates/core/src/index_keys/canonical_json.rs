//! SQLite's `json()` keeps object keys in insertion order, so `{"a":1,"b":2}` and
//! `{"b":2,"a":1}` would group as different list items. List items are canonicalized here
//! before they are written to `properties.value_text`.
//!
//! Arrays keep their order. Numbers keep the type serde_json parsed them as, so `1` and
//! `1.0` stay distinct (the schema's `jtype` column depends on that).

use serde_json::Value;

use crate::{Error, Result};

/// Compact JSON text with every object's keys in sorted (byte) order, recursively.
pub fn canonicalize(value: &Value) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

pub fn canonicalize_str(text: &str) -> Result<String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| Error::InvalidIndexValue(format!("not valid JSON: {error}")))?;
    Ok(canonicalize(&value))
}

fn write(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_order_does_not_change_the_text() {
        let a = canonicalize_str(r#"{"b":2,"a":{"y":[1,{"d":1,"c":2}],"x":null}}"#).unwrap();
        let b = canonicalize_str(r#"{ "a": {"x": null, "y": [1, {"c": 2, "d": 1}]}, "b": 2 }"#)
            .unwrap();
        assert_eq!(a, b);
        assert_eq!(a, r#"{"a":{"x":null,"y":[1,{"c":2,"d":1}]},"b":2}"#);
    }

    #[test]
    fn array_order_and_json_types_are_kept_distinct() {
        assert_ne!(
            canonicalize_str("[1,2]").unwrap(),
            canonicalize_str("[2,1]").unwrap()
        );
        let texts: Vec<String> = ["1", "1.0", "true", "\"1\"", "null"]
            .iter()
            .map(|t| canonicalize_str(t).unwrap())
            .collect();
        let unique: std::collections::BTreeSet<_> = texts.iter().collect();
        assert_eq!(unique.len(), 5, "{texts:?}");
    }

    #[test]
    fn large_integers_and_escapes_survive() {
        assert_eq!(
            canonicalize_str("[9007199254740993]").unwrap(),
            "[9007199254740993]"
        );
        assert_eq!(
            canonicalize_str(r#"{"q\"":"a\nb"}"#).unwrap(),
            r#"{"q\"":"a\nb"}"#
        );
    }

    #[test]
    fn invalid_json_is_an_error() {
        assert!(canonicalize_str("{").is_err());
    }
}
