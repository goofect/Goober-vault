//! Serializing values back into Markdown and editing YAML list items in place.

use super::*;

pub(super) fn serialize_patch_value(value: &Value, origin: PropertyOrigin) -> String {
    match (value, origin) {
        (Value::String(s), PropertyOrigin::Line | PropertyOrigin::Span) => s.clone(),
        (Value::String(s), _) => yaml_string(s),
        _ => value.to_string(),
    }
}

/// A scalar inside a list. Every list is YAML, `key::` lines included, so a link or a
/// comma has to be quoted to stay one item.
pub(super) fn serialize_list_item(value: &Value) -> String {
    match value {
        Value::String(s) if s.contains([',', '[', ']', '{', '}']) => value.to_string(),
        Value::String(s) => yaml_string(s),
        _ => value.to_string(),
    }
}

/// A YAML scalar for `s`: plain when that reads back as exactly the same string,
/// double-quoted otherwise (empty, reserved words, numbers, `: `, ` #`, links...).
pub(super) fn yaml_string(s: &str) -> String {
    let special_start = s
        .chars()
        .next()
        .is_none_or(|c| "-?:,[]{}#&*!|>'\"%@`".contains(c));
    let plain_ok = !special_start
        && s == s.trim()
        && !s.contains(['\n', '\r', '\t'])
        && YamlLoader::load_from_str(&format!("v: {s}\n"))
            .ok()
            .and_then(|docs| docs.first().map(|doc| doc["v"].clone()))
            == Some(Yaml::String(s.to_string()));
    if plain_ok {
        s.to_string()
    } else {
        serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
    }
}

pub(crate) fn migration_key_yaml_string(s: &str) -> String {
    yaml_string(s)
}

pub(super) fn newline_for(offsets: &SourceOffsetMap) -> &'static str {
    match offsets.dominant_terminator() {
        LineTerminator::Lf => "\n",
        LineTerminator::CrLf => "\r\n",
        LineTerminator::Cr => "\r",
    }
}

pub(super) fn replace_source_span(
    offsets: &SourceOffsetMap,
    range: std::ops::Range<usize>,
    replacement: &str,
) -> Result<String> {
    offsets
        .apply_source_edit(range, replacement)
        .map_err(|error| {
            Error::UnsafePatch(format!("source span cannot be edited safely: {error}"))
        })
}

pub(super) fn list_item_spans(
    source: &str,
    span: &ByteSpan,
) -> Result<Vec<std::ops::Range<usize>>> {
    let start = span.start as usize;
    let end = span.end as usize;
    let raw = source
        .get(start..end)
        .ok_or_else(|| Error::UnsafePatch("list value span is outside the source".into()))?;
    let first_token = line_table(raw)
        .into_iter()
        .find_map(|(line_start, line_end, _)| {
            let line = &raw[line_start..line_end];
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                None
            } else {
                let indent = line.len() - trimmed.len();
                Some((line_start + indent, trimmed))
            }
        });
    let Some((token_start, token)) = first_token else {
        return Err(Error::UnsafePatch("list value has no source items".into()));
    };
    if token.starts_with('[') {
        return flow_list_item_spans(raw, start, token_start);
    }
    block_list_item_spans(raw, start)
}

pub(super) fn flow_list_has_comment(raw: &str, opening: usize, closing: usize) -> bool {
    let bytes = raw.as_bytes();
    let mut position = opening + 1;
    let mut quote = None;
    let mut escaped = false;
    while position < closing {
        let byte = bytes[position];
        if let Some(active_quote) = quote {
            if active_quote == b'"' && escaped {
                escaped = false;
            } else if active_quote == b'"' && byte == b'\\' {
                escaped = true;
            } else if byte == active_quote {
                if active_quote == b'\'' && bytes.get(position + 1) == Some(&b'\'') {
                    position += 2;
                    continue;
                }
                quote = None;
            }
            position += 1;
            continue;
        }
        if byte == b'#' && (position == 0 || bytes[position - 1].is_ascii_whitespace()) {
            return true;
        }
        if matches!(byte, b'"' | b'\'') {
            quote = Some(byte);
        }
        position += 1;
    }
    false
}

pub(super) fn append_list_item(
    source: &str,
    offsets: &SourceOffsetMap,
    span: &ByteSpan,
    item_spans: &[std::ops::Range<usize>],
    value: &Value,
) -> Result<String> {
    let start = span.start as usize;
    let end = span.end as usize;
    let raw = source
        .get(start..end)
        .ok_or_else(|| Error::UnsafePatch("list value span is outside the source".into()))?;
    let serialized = serialize_list_item(value);
    let (token_start, token) = line_table(raw)
        .into_iter()
        .find_map(|(line_start, line_end, _)| {
            let line = &raw[line_start..line_end];
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                None
            } else {
                let indent = line.len() - trimmed.len();
                Some((line_start + indent, trimmed))
            }
        })
        .ok_or_else(|| Error::UnsafePatch("list value has no source items".into()))?;

    if token.starts_with('[') {
        let close = raw
            .rfind(']')
            .ok_or_else(|| Error::UnsafePatch("flow list is missing its closing bracket".into()))?;
        if flow_list_has_comment(raw, token_start, close) {
            return Err(Error::UnsafePatch(
                "flow-list comments prevent a safe append".into(),
            ));
        }
        let insertion = if item_spans.is_empty() {
            serialized
        } else {
            let tail_start = item_spans
                .last()
                .map(|range| range.end.saturating_sub(start))
                .unwrap_or(close);
            let tail = raw.get(tail_start..close).ok_or_else(|| {
                Error::UnsafePatch("flow-list item spans do not match the source".into())
            })?;
            if tail.trim_end().ends_with(',') {
                format!(" {serialized}")
            } else {
                format!(", {serialized}")
            }
        };
        return replace_source_span(offsets, (start + close)..(start + close), &insertion);
    }

    let last = item_spans.last().ok_or_else(|| {
        Error::UnsafePatch("an empty block list cannot be appended safely".into())
    })?;
    let last_line_start = last.start.saturating_sub(start);
    let (line_start, line_end, after_line, indent) = line_table(raw)
        .into_iter()
        .find_map(|(line_start, line_end, after_line)| {
            if line_start <= last_line_start && last_line_start <= line_end {
                let line = &raw[line_start..line_end];
                let trimmed = line.trim_start();
                Some((line_start, line_end, after_line, line.len() - trimmed.len()))
            } else {
                None
            }
        })
        .ok_or_else(|| Error::UnsafePatch("list item line cannot be found safely".into()))?;
    let item_line = raw
        .get(line_start..line_end)
        .unwrap_or_default()
        .trim_start();
    if !(item_line == "-" || item_line.starts_with("- ")) {
        return Err(Error::UnsafePatch(
            "list is not a simple YAML sequence".into(),
        ));
    }
    let newline = newline_for(offsets);
    let indentation = " ".repeat(indent);
    let insertion = if after_line == line_end {
        format!("{newline}{indentation}- {serialized}")
    } else {
        format!("{indentation}- {serialized}{newline}")
    };
    let insertion_at = start + after_line;
    replace_source_span(offsets, insertion_at..insertion_at, &insertion)
}

pub(super) fn remove_list_item(
    source: &str,
    offsets: &SourceOffsetMap,
    span: &ByteSpan,
    item_spans: &[std::ops::Range<usize>],
    index: usize,
) -> Result<String> {
    let start = span.start as usize;
    let end = span.end as usize;
    let raw = source
        .get(start..end)
        .ok_or_else(|| Error::UnsafePatch("list value span is outside the source".into()))?;
    let (token_start, token) = line_table(raw)
        .into_iter()
        .find_map(|(line_start, line_end, _)| {
            let line = &raw[line_start..line_end];
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                None
            } else {
                let indent = line.len() - trimmed.len();
                Some((line_start + indent, trimmed))
            }
        })
        .ok_or_else(|| Error::UnsafePatch("list value has no source items".into()))?;
    let item = item_spans
        .get(index)
        .ok_or_else(|| Error::UnsafePatch(format!("list has no item at index {index}")))?;
    let original = source
        .get(item.clone())
        .ok_or_else(|| Error::UnsafePatch("list item has an invalid source span".into()))?;
    if original.trim_start().starts_with(['&', '!', '*']) {
        return Err(Error::UnsafePatch(
            "anchored, aliased, or tagged list items cannot be removed safely".into(),
        ));
    }

    if token.starts_with('[') {
        let close = raw
            .rfind(']')
            .ok_or_else(|| Error::UnsafePatch("flow list is missing its closing bracket".into()))?;
        if flow_list_has_comment(raw, token_start, close) {
            return Err(Error::UnsafePatch(
                "flow-list comments prevent a safe removal".into(),
            ));
        }
        if item_spans.len() == 1 {
            return replace_source_span(offsets, start..end, "[]");
        }
        let range = if index == 0 {
            item.start..item_spans[1].start
        } else {
            item_spans[index - 1].end..item.end
        };
        return replace_source_span(offsets, range, "");
    }

    let local_item_start = item.start.saturating_sub(start);
    let (line_start, line_end, after_line, indent) = line_table(raw)
        .into_iter()
        .find_map(|(line_start, line_end, after_line)| {
            if line_start <= local_item_start && local_item_start <= line_end {
                let line = &raw[line_start..line_end];
                let trimmed = line.trim_start();
                Some((line_start, line_end, after_line, line.len() - trimmed.len()))
            } else {
                None
            }
        })
        .ok_or_else(|| Error::UnsafePatch("list item line cannot be found safely".into()))?;
    let item_line = raw
        .get(line_start..line_end)
        .unwrap_or_default()
        .trim_start();
    if !(item_line == "-" || item_line.starts_with("- ")) {
        return Err(Error::UnsafePatch(
            "list is not a simple YAML sequence".into(),
        ));
    }
    if item_spans.len() == 1 {
        let terminator = raw.get(line_end..after_line).unwrap_or_default();
        // At the key's own column `[]` would not be the key's value: indent it past the key.
        let indent = if indent == 0 { 2 } else { indent };
        let replacement = format!("{}[]{terminator}", " ".repeat(indent));
        return replace_source_span(
            offsets,
            (start + line_start)..(start + after_line),
            &replacement,
        );
    }
    // The last line has no break of its own inside the value: take the one before it.
    let from = if after_line == line_end {
        let before = &raw[..line_start];
        let before = before.strip_suffix('\n').unwrap_or(before);
        before.strip_suffix('\r').unwrap_or(before).len()
    } else {
        line_start
    };
    replace_source_span(offsets, (start + from)..(start + after_line), "")
}

pub(super) fn block_list_item_spans(
    raw: &str,
    source_start: usize,
) -> Result<Vec<std::ops::Range<usize>>> {
    let lines = line_table(raw);
    let first = lines
        .iter()
        .find_map(|&(line_start, line_end, _)| {
            let line = &raw[line_start..line_end];
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let indent = line.len() - trimmed.len();
            (trimmed == "-" || trimmed.starts_with("- ")).then_some((line_start, line_end, indent))
        })
        .ok_or_else(|| Error::UnsafePatch("list is not a simple YAML sequence".into()))?;
    let (_, _, sequence_indent) = first;
    let mut item_spans = Vec::new();
    for &(line_start, line_end, _) in &lines {
        let line = &raw[line_start..line_end];
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - trimmed.len();
        if indent < sequence_indent {
            break;
        }
        if indent > sequence_indent {
            return Err(Error::UnsafePatch(
                "multiline list items cannot be edited safely".into(),
            ));
        }
        let Some(after_dash) = trimmed.strip_prefix('-') else {
            break;
        };
        if !after_dash.is_empty() && !after_dash.starts_with(char::is_whitespace) {
            break;
        }
        let mut value_start = line_start + indent + 1;
        while value_start < line_end
            && raw
                .as_bytes()
                .get(value_start)
                .is_some_and(u8::is_ascii_whitespace)
        {
            value_start += 1;
        }
        let local_start = value_start - line_start;
        if matches!(line.as_bytes().get(local_start), Some(b'|') | Some(b'>')) {
            return Err(Error::UnsafePatch(
                "block scalar list items cannot be edited safely".into(),
            ));
        }
        let local_end = yaml_value_end(line, local_start);
        item_spans.push((source_start + value_start)..(source_start + line_start + local_end));
    }
    Ok(item_spans)
}

pub(super) fn flow_list_item_spans(
    raw: &str,
    source_start: usize,
    opening: usize,
) -> Result<Vec<std::ops::Range<usize>>> {
    let bytes = raw.as_bytes();
    let mut position = opening + 1;
    let mut spans = Vec::new();
    let mut item_just_finished = false;
    loop {
        while position < bytes.len() {
            if bytes[position].is_ascii_whitespace() {
                position += 1;
            } else if bytes[position] == b'#'
                && (position == 0 || bytes[position - 1].is_ascii_whitespace())
            {
                while position < bytes.len() && !matches!(bytes[position], b'\r' | b'\n') {
                    position += 1;
                }
            } else {
                break;
            }
        }
        match bytes.get(position) {
            Some(b']') => return Ok(spans),
            Some(b',') if item_just_finished => {
                position += 1;
                item_just_finished = false;
                continue;
            }
            Some(b',') => {
                return Err(Error::UnsafePatch(
                    "empty flow-list items cannot be edited safely".into(),
                ));
            }
            Some(_) if item_just_finished => {
                return Err(Error::UnsafePatch(
                    "flow-list item boundaries cannot be identified safely".into(),
                ));
            }
            Some(_) => {}
            None => {
                return Err(Error::UnsafePatch(
                    "flow list is missing its closing bracket".into(),
                ));
            }
        }

        let item_start = position;
        let mut nested = Vec::<u8>::new();
        let mut quote = None;
        let mut escaped = false;
        let mut item_end = None;
        while position < bytes.len() {
            let byte = bytes[position];
            if let Some(active_quote) = quote {
                if active_quote == b'"' && escaped {
                    escaped = false;
                    position += 1;
                    continue;
                }
                if active_quote == b'"' && byte == b'\\' {
                    escaped = true;
                    position += 1;
                    continue;
                }
                if byte == active_quote {
                    if active_quote == b'\'' && bytes.get(position + 1) == Some(&b'\'') {
                        position += 2;
                        continue;
                    }
                    quote = None;
                }
                position += 1;
                continue;
            }
            match byte {
                b'"' | b'\'' => {
                    quote = Some(byte);
                    position += 1;
                }
                b'[' => {
                    nested.push(b']');
                    position += 1;
                }
                b'{' => {
                    nested.push(b'}');
                    position += 1;
                }
                b']' if nested.last() == Some(&b']') => {
                    nested.pop();
                    position += 1;
                }
                b'}' if nested.last() == Some(&b'}') => {
                    nested.pop();
                    position += 1;
                }
                b']' if nested.is_empty() => {
                    item_end = Some(position);
                    break;
                }
                b',' if nested.is_empty() => {
                    item_end = Some(position);
                    break;
                }
                b'#' if nested.is_empty()
                    && (position == item_start || bytes[position - 1].is_ascii_whitespace()) =>
                {
                    item_end = Some(position);
                    while position < bytes.len() && !matches!(bytes[position], b'\r' | b'\n') {
                        position += 1;
                    }
                    break;
                }
                _ => position += 1,
            }
        }
        let end = item_end
            .ok_or_else(|| Error::UnsafePatch("flow-list item has no safe ending".into()))?;
        let mut trimmed_end = end;
        while trimmed_end > item_start && bytes[trimmed_end - 1].is_ascii_whitespace() {
            trimmed_end -= 1;
        }
        if trimmed_end == item_start {
            return Err(Error::UnsafePatch(
                "empty flow-list items cannot be edited safely".into(),
            ));
        }
        spans.push((source_start + item_start)..(source_start + trimmed_end));
        item_just_finished = true;
    }
}
