//! Front matter and inline-property text: YAML values, bounds, key-value splitting and blocks by offset.

use super::*;

impl PropertyType {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "text" => Some(Self::Text),
            "number" => Some(Self::Number),
            "boolean" => Some(Self::Boolean),
            "date" => Some(Self::Date),
            "datetime" => Some(Self::Datetime),
            "link" => Some(Self::Link),
            "enum" => Some(Self::Enum),
            "list" => Some(Self::List),
            _ => None,
        }
    }
}

pub(super) fn json_from_yaml(yaml: &Yaml) -> Value {
    match yaml {
        Yaml::Integer(v) => Value::from(*v),
        Yaml::Real(v) => v
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(v.clone())),
        Yaml::String(v) => Value::String(v.clone()),
        Yaml::Boolean(v) => Value::Bool(*v),
        Yaml::Array(values) => Value::Array(values.iter().map(json_from_yaml).collect()),
        Yaml::Hash(values) => Value::Object(
            values
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        Yaml::String(s) => s.clone(),
                        _ => json_from_yaml(k).to_string(),
                    };
                    (key, json_from_yaml(v))
                })
                .collect(),
        ),
        _ => Value::Null,
    }
}

pub(super) fn parse_value(raw: &str) -> Value {
    let raw = raw.trim();
    if raw.is_empty() {
        return Value::Null;
    }
    // `!unset` is a Notes sentinel, not a YAML tag. Preserve it as ordinary text
    // before the YAML reader can interpret the leading `!` as a tag marker.
    if raw == "!unset" {
        return Value::String(raw.to_string());
    }
    if raw.starts_with("[[") && raw.ends_with("]]") {
        return Value::String(raw.to_string());
    }
    YamlLoader::load_from_str(&format!("value: {raw}\n"))
        .ok()
        .and_then(|docs| docs.first().cloned())
        .and_then(|root| {
            root["value"]
                .clone()
                .into_string()
                .map(Value::String)
                .or_else(|| {
                    let v = root["value"].clone();
                    match v {
                        Yaml::BadValue => None,
                        other => Some(json_from_yaml(&other)),
                    }
                })
        })
        .unwrap_or_else(|| Value::String(raw.to_string()))
}

pub(super) fn line_table(source: &str) -> Vec<(usize, usize, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, b) in source.bytes().enumerate() {
        if b == b'\n' {
            let end = if i > start && source.as_bytes()[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            lines.push((start, end, i + 1));
            start = i + 1;
        } else if b == b'\r' && source.as_bytes().get(i + 1) != Some(&b'\n') {
            lines.push((start, i, i + 1));
            start = i + 1;
        }
    }
    if start <= source.len() {
        lines.push((start, source.len(), source.len()));
    }
    lines
}

pub(super) fn frontmatter_bounds(
    source: &str,
    lines: &[(usize, usize, usize)],
) -> Option<(usize, usize)> {
    let first = *lines.first()?;
    let mut first_text = source.get(first.0..first.1)?;
    if let Some(rest) = first_text.strip_prefix('\u{feff}') {
        first_text = rest;
    }
    if first_text.trim() != "---" {
        return None;
    }
    for &(start, end, _) in lines.iter().skip(1) {
        if source.get(start..end)?.trim() == "---" {
            let yaml_start = lines.first().map(|line| line.2).unwrap_or(start);
            return Some((yaml_start, start));
        }
    }
    None
}

/// Index of the last line that belongs to the front matter key at `index`.
/// Continuation lines are blank, indented, or `- ` items of a block list written
/// at the key's own indent. Trailing blank lines are not part of the value.
pub(super) fn frontmatter_value_last_line(
    source: &str,
    lines: &[(usize, usize, usize)],
    index: usize,
    fm_end: usize,
) -> usize {
    let mut last = index;
    for (offset, &(start, end, _)) in lines.iter().enumerate().skip(index + 1) {
        if start >= fm_end {
            break;
        }
        let text = &source[start..end];
        let continues = text.trim().is_empty()
            || text.starts_with(char::is_whitespace)
            || text == "-"
            || text.starts_with("- ");
        if !continues {
            break;
        }
        if !text.trim().is_empty() {
            last = offset;
        }
    }
    last
}

pub(super) fn parse_multiline_value(text: &str, key: &str) -> Option<Value> {
    let docs = YamlLoader::load_from_str(text).ok()?;
    let root = docs.first()?;
    match root {
        Yaml::Hash(map) => map
            .iter()
            .find(|(k, _)| k.as_str() == Some(key))
            .map(|(_, v)| json_from_yaml(v)),
        _ => None,
    }
}

pub(super) fn split_key_value(line: &str, delimiter: &str) -> Option<(String, usize, usize)> {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let key_end = trimmed.find(delimiter)?;
    let key = trimmed[..key_end].trim();
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' '))
    {
        return None;
    }
    let value_start = indent + key_end + delimiter.len();
    let mut start = value_start;
    while line
        .as_bytes()
        .get(start)
        .is_some_and(u8::is_ascii_whitespace)
    {
        start += 1;
    }
    let value_end = yaml_value_end(line, start);
    Some((key.to_string(), start, value_end))
}

/// A top-level front matter `key:` line. Unlike `key::` lines, YAML allows quoted keys
/// and punctuation; a key left unread here could be added a second time.
pub(super) fn split_yaml_key(line: &str) -> Option<(String, usize, usize)> {
    let first = line.chars().next()?;
    let (key, colon) = if matches!(first, '"' | '\'') {
        let mut chars = line.char_indices().skip(1).peekable();
        let close = loop {
            let (i, c) = chars.next()?;
            if c == '\\' && first == '"' {
                chars.next();
            } else if c == first {
                // `''` is an escaped quote inside a single quoted key.
                if first == '\'' && chars.peek().is_some_and(|&(_, next)| next == first) {
                    chars.next();
                } else {
                    break i;
                }
            }
        };
        let colon = close + 1 + line[close + 1..].find(|c: char| !c.is_whitespace())?;
        if !line[colon..].starts_with(':') {
            return None;
        }
        let docs = YamlLoader::load_from_str(&line[..=close]).ok()?;
        (docs.first()?.as_str()?.to_string(), colon)
    } else {
        if "[]{},#&*!|>%@`".contains(first)
            || ["-", "?", ":"].contains(&line.split_whitespace().next()?)
        {
            return None;
        }
        let Some(colon) = line
            .match_indices(':')
            .map(|(i, _)| i)
            .find(|&i| line[i + 1..].chars().next().is_none_or(char::is_whitespace))
        else {
            return split_key_value(line, ":");
        };
        let key = line[..colon].trim();
        if key.contains(" #") {
            return None;
        }
        (key.to_string(), colon)
    };
    let value = &line[colon + 1..];
    let start = line.len() - value.trim_start().len();
    Some((key, start, yaml_value_end(line, start)))
}

/// Bytes taken by indentation and a `- `, `* `, `+ ` or `1. ` list marker; 0 without one.
pub(super) fn list_marker_len(line: &str) -> usize {
    let rest = line.trim_start();
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let marker = match rest[digits..].chars().next() {
        Some('.' | ')') if digits > 0 => digits + 1,
        Some('-' | '*' | '+') if digits == 0 => 1,
        _ => return 0,
    };
    let after = &rest[marker..];
    if after.starts_with([' ', '\t']) {
        line.len() - after.trim_start().len()
    } else {
        0
    }
}

pub(super) fn yaml_value_end(line: &str, start: usize) -> usize {
    let bytes = line.as_bytes();
    let mut quote = None;
    let mut escaped = false;
    let mut end = line.len();
    for i in start..bytes.len() {
        let c = bytes[i] as char;
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' && quote == Some('"') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c == '#' && (i == start || bytes[i - 1].is_ascii_whitespace()) {
            end = i;
            break;
        }
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    end
}

pub(super) fn block_for_offset(analysis: &Analysis, offset: usize) -> Option<&Block> {
    analysis
        .blocks
        .iter()
        .filter(|b| b.byte_start as usize <= offset && offset < b.byte_end as usize)
        // A one-item list spans exactly its item: the item owns what is written there.
        .min_by_key(|b| (b.byte_end - b.byte_start, b.kind == "list"))
}

pub(super) fn block_id(block: Option<&Block>, ids: &[String]) -> (Option<String>, Option<u32>) {
    let Some(block) = block else {
        return (None, None);
    };
    let id = ids.get(block.ordinal as usize).cloned();
    (id, Some(block.ordinal))
}
