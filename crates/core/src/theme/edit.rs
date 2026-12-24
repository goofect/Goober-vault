//! The theme editor's side of a theme file (REQ-WRK-55): its content as written, what unsaved
//! content would draw, and the bytes a save writes.

use super::*;
use crate::ordered_json::OrderedValue;

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// A theme as its file writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ThemeDocument {
    pub id: String,
    pub name: String,
    /// Values by token name.
    pub tokens: BTreeMap<String, String>,
    /// Dark's own colors. None gives light and dark the same ones.
    #[serde(default)]
    pub dark: Option<BTreeMap<String, String>>,
}

impl ThemeDocument {
    fn value(&self) -> Value {
        let strings = |map: &BTreeMap<String, String>| {
            Value::Object(
                map.iter()
                    .map(|(name, value)| (name.clone(), Value::String(value.clone())))
                    .collect(),
            )
        };
        let mut members = Map::new();
        members.insert("id".into(), Value::String(self.id.clone()));
        members.insert("name".into(), Value::String(self.name.clone()));
        members.insert("tokens".into(), strings(&self.tokens));
        if let Some(dark) = &self.dark {
            members.insert("dark".into(), strings(dark));
        }
        Value::Object(members)
    }
}

/// What `document` would draw if it were the file. The same reader as a saved theme decides.
pub fn preview_theme(document: &ThemeDocument) -> Result<ThemeLoad, String> {
    let value = document.value();
    let variables = parse_theme(&value, &document.id).map_err(|error| error.message)?;
    let (window_material, _) = parse_window_material(&value);
    let path = format!(".notes-app/themes/{}.tokens.json", document.id);
    Ok(ThemeLoad {
        diagnostics: variables
            .warnings
            .into_iter()
            .map(|warning| {
                diagnostic(
                    path.clone(),
                    ThemeDiagnosticKind::Contrast,
                    ThemeDiagnosticSeverity::Warning,
                    warning,
                )
            })
            .collect(),
        theme_id: Some(document.id.clone()),
        css_variables: variables.shared,
        light_css_variables: variables.light,
        dark_css_variables: variables.dark,
        window_material,
    })
}

/// The bytes of a theme's file, for the editor.
pub(crate) fn theme_bytes(theme_directory: &Path, id: &str) -> Result<Option<Vec<u8>>, String> {
    if !valid_theme_id(id) {
        return Err("The theme ID is invalid.".into());
    }
    if let Some(message) = theme_directory_problem(theme_directory) {
        return Err(message);
    }
    read_json_bytes(
        &theme_directory.join(format!("{id}.tokens.json")),
        MAX_THEME_BYTES,
    )
}

/// The content of a theme file that loads.
pub(crate) fn read_document(bytes: &[u8], id: &str) -> Result<ThemeDocument, String> {
    ordered(bytes)?;
    let value = serde_json::from_slice::<Value>(json_payload(bytes))
        .map_err(|error| format!("The theme file is not valid JSON: {error}."))?;
    parse_theme(&value, id).map_err(|error| error.message)?;
    let strings = |member: &str| {
        value.get(member).and_then(Value::as_object).map(|map| {
            map.iter()
                .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
                .collect::<BTreeMap<_, _>>()
        })
    };
    Ok(ThemeDocument {
        id: id.to_string(),
        name: value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        tokens: strings("tokens").unwrap_or_default(),
        dark: strings("dark"),
    })
}

/// Refuses a file that repeats a member, which a rewrite would silently drop.
fn ordered(bytes: &[u8]) -> Result<OrderedValue, String> {
    serde_json::from_slice(json_payload(bytes))
        .map_err(|error| format!("The theme file is not valid JSON: {error}."))
}

/// The file with what differs between `before` and `after` changed, and checked by the theme
/// reader. Member order, a byte order mark and the line ending are kept.
pub(crate) fn rewrite(
    bytes: &[u8],
    before: &ThemeDocument,
    after: &ThemeDocument,
) -> Result<Vec<u8>, String> {
    if before.id != after.id {
        return Err("A theme's ID cannot be changed.".into());
    }
    if before == after {
        return Ok(bytes.to_vec());
    }
    let mut raw = ordered(bytes)?;
    if before.name != after.name {
        raw.insert("name", OrderedValue::String(after.name.clone()))?;
    }
    update(&mut raw, "tokens", &before.tokens, &after.tokens)?;
    match (&before.dark, &after.dark) {
        (_, None) => {
            raw.remove("dark");
        }
        (before, Some(after)) => {
            if raw.get("dark").is_none() {
                raw.insert("dark", OrderedValue::Object(Vec::new()))?;
            }
            update(
                &mut raw,
                "dark",
                before.as_ref().unwrap_or(&BTreeMap::new()),
                after,
            )?;
        }
    }
    encode(&raw, bytes, &after.id)
}

/// A copy of `source` under another ID and name.
pub(crate) fn copy_bytes(source: &[u8], id: &str, name: &str) -> Result<Vec<u8>, String> {
    let mut raw = ordered(source)?;
    raw.insert("id", OrderedValue::String(id.into()))?;
    raw.insert("name", OrderedValue::String(name.into()))?;
    encode(&raw, source, id)
}

/// A theme that sets nothing yet. Dark starts with its own colors, so that a color chosen for
/// one appearance does not have to be readable in the other.
pub(crate) fn empty_bytes(id: &str, name: &str) -> Result<Vec<u8>, String> {
    let empty = ThemeDocument {
        id: id.into(),
        name: name.into(),
        tokens: BTreeMap::new(),
        dark: Some(BTreeMap::new()),
    };
    copy_bytes(empty.value().to_string().as_bytes(), id, name)
}

fn update(
    raw: &mut OrderedValue,
    member: &str,
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> Result<(), String> {
    let map = raw
        .get_mut(member)
        .ok_or_else(|| format!("The theme has no `{member}` object."))?;
    for name in before.keys().filter(|name| !after.contains_key(*name)) {
        map.remove(name);
    }
    for (name, value) in after {
        if before.get(name) != Some(value) {
            map.insert(name, OrderedValue::String(value.clone()))?;
        }
    }
    Ok(())
}

fn encode(raw: &OrderedValue, original: &[u8], id: &str) -> Result<Vec<u8>, String> {
    let mut text = serde_json::to_string_pretty(raw)
        .map_err(|error| format!("The theme could not be written: {error}."))?;
    text.push('\n');
    if original.windows(2).any(|pair| pair == b"\r\n") {
        text = text.replace('\n', "\r\n");
    }
    let mut bytes = Vec::new();
    if original.starts_with(BOM) {
        bytes.extend_from_slice(BOM);
    }
    bytes.extend_from_slice(text.as_bytes());
    if bytes.len() as u64 > MAX_THEME_BYTES {
        return Err(format!(
            "The theme would exceed the {MAX_THEME_BYTES}-byte limit."
        ));
    }
    read_document(&bytes, id)?;
    Ok(bytes)
}
