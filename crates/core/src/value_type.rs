//! The value types a property can hold, and how an untyped value is classified. A pure
//! domain module: the catalog records a value's type with this, and metadata validates
//! against it, without either depending on the other.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PropertyType {
    Text,
    Number,
    Boolean,
    Date,
    Datetime,
    Link,
    Enum,
    List,
}

pub(crate) fn property_type(value: &Value) -> PropertyType {
    match value {
        Value::Bool(_) => PropertyType::Boolean,
        Value::Number(_) => PropertyType::Number,
        Value::Array(_) | Value::Object(_) => PropertyType::List,
        Value::String(s) if s.starts_with("[[") && s.ends_with("]]") => PropertyType::Link,
        Value::String(s) if is_date(s) => PropertyType::Date,
        Value::String(s) if is_datetime(s) => PropertyType::Datetime,
        _ => PropertyType::Text,
    }
}

pub(crate) fn is_date(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

pub(crate) fn is_datetime(value: &str) -> bool {
    value.contains('T') && value.len() >= 16
}
