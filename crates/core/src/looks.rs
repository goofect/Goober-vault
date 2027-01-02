//! Looks for single notes and single spaces (REQ-WRK-30, REQ-WRK-31, REQ-WRK-59). A look is a
//! named set of values in `.notes-app/looks.json`, with colors of its own for dark:
//!
//! ```json
//! { "version": 1, "notes": { "alpha": { "values": { "font-size": "18px" }, "dark": {} } } }
//! ```
//!
//! The app writes the CSS itself, from a list of properties that can change how something
//! looks and cannot hide it, so a look needs no switch. The catalog says which note has which
//! look, and a layout file says which space has which. A name that only the vault's own
//! stylesheet styles can be given too, and applies while that file is on.
//!
//! Looks used to be marked blocks in that stylesheet. They are read from there until the
//! first change, which moves them into `looks.json` and keeps a copy of the old file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::css::{MAX_FREE_FORM_CSS_BYTES, read_free_form_css, with_theme_names};
use crate::free_form::STYLESHEET_PATH;
use crate::ordered_json::OrderedValue;
use crate::style_maker::{
    BlockStatus, StyleDeclaration, read_blocks, remove_block, valid_style_tag, validate_declaration,
};
use crate::theme::{ThemeLoad, load_theme, valid_theme_id};
use crate::{Error, Result};

/// The looks, relative to the vault root.
pub const LOOKS_PATH: &str = ".notes-app/looks.json";
/// Where the stylesheet is copied before its look blocks are moved out.
pub const BACKUP_PATH: &str = ".notes-app/themes/free-form.before-looks.css";
pub(crate) const MAX_LOOKS_BYTES: usize = 256 * 1024;
const BOM: char = '\u{feff}';
/// The value of a note's look that names a theme, which the look's other values lie on.
const THEME: &str = "theme";

/// What a look is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LookTarget {
    Note,
    Space,
}

impl LookTarget {
    const ALL: [Self; 2] = [Self::Note, Self::Space];

    /// The member of `looks.json` that holds this kind.
    fn section(self) -> &'static str {
        match self {
            Self::Note => "notes",
            Self::Space => "spaces",
        }
    }

    /// What a block id in the stylesheet starts with.
    fn prefix(self) -> &'static str {
        match self {
            Self::Note => "look-",
            Self::Space => "space-",
        }
    }

    fn selector(self, name: &str) -> String {
        match self {
            Self::Note => format!("[data-part=\"editor\"][data-look~=\"{name}\"]"),
            Self::Space => format!("[data-part=\"space\"][data-style~=\"{name}\"]"),
        }
    }

    /// Whether a block's one selector is this look's. A note's look made before it had an
    /// attribute of its own names `data-style`.
    fn is_selector(self, selector: &str, name: &str) -> bool {
        selector == self.selector(name)
            || (self == Self::Note
                && selector == format!("[data-part=\"editor\"][data-style~=\"{name}\"]"))
    }
}

/// One property of a look and its CSS value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LookValue {
    pub property: String,
    pub value: String,
}

/// One change to a look: a new value, or none to take the property out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LookChange {
    pub property: String,
    pub value: Option<String>,
    /// The change is to what the look shows in dark.
    #[serde(default)]
    pub dark: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NoteLook {
    pub target: LookTarget,
    /// The style tag, which is also the look's name.
    pub name: String,
    pub values: Vec<LookValue>,
    /// What replaces them in dark.
    pub dark: Vec<LookValue>,
    /// Why only the stylesheet itself can change this look. Absent when the controls can.
    pub by_hand: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct NoteLooks {
    pub looks: Vec<NoteLook>,
    /// The look of each note that has one, by path.
    pub notes: BTreeMap<String, String>,
    /// The CSS of the looks above, written by the app.
    pub css: String,
    /// The themes those looks name for a note, without the ones that do not load.
    pub themes: Vec<ThemeLoad>,
}

// ---------------------------------------------------------------------------------------------
// What a look may hold
// ---------------------------------------------------------------------------------------------

/// The least and most of a length in each unit it may be written in.
type Bounds = &'static [(&'static str, f64, f64)];

const TEXT_SIZE: Bounds = &[
    ("px", 8.0, 96.0),
    ("em", 0.5, 6.0),
    ("rem", 0.5, 6.0),
    ("pt", 6.0, 72.0),
];
const LINE_HEIGHT: Bounds = &[("em", 0.8, 6.0), ("px", 10.0, 240.0)];
const MEASURE: Bounds = &[
    ("px", 200.0, 4000.0),
    ("ch", 20.0, 400.0),
    ("em", 12.0, 250.0),
    ("rem", 12.0, 250.0),
];
const PADDING: Bounds = &[("px", 0.0, 200.0), ("em", 0.0, 12.0), ("rem", 0.0, 12.0)];
const BORDER: Bounds = &[("px", 0.0, 20.0), ("em", 0.0, 1.0)];
const GRAPHIC: Bounds = &[("px", 0.0, 400.0)];

/// The most values one property takes, and the range of each. Nothing here can hide what it
/// is on or move it off the window.
fn lengths(property: &str) -> Option<(usize, Bounds)> {
    Some(match property {
        "font-size" | "--text-size" => (1, TEXT_SIZE),
        "--measure" => (1, MEASURE),
        "padding" | "border-radius" => (4, PADDING),
        "padding-block" | "padding-inline" => (2, PADDING),
        "border-width" => (4, BORDER),
        "--graphic-burst" | "--graphic-curl" => (1, GRAPHIC),
        "--editor-line-height"
        | "--editor-h1-line-height"
        | "--editor-h2-line-height"
        | "--editor-h3-line-height"
        | "--editor-h4-line-height"
        | "--editor-h5-line-height"
        | "--editor-h6-line-height" => (1, LINE_HEIGHT),
        _ => return None,
    })
}

fn within(part: &str, bounds: Bounds) -> bool {
    if part == "0" {
        return bounds.iter().any(|&(_, least, _)| least <= 0.0);
    }
    bounds.iter().any(|&(unit, least, most)| {
        part.strip_suffix(unit)
            .filter(|number| {
                !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            })
            .and_then(|number| number.parse::<f64>().ok())
            .is_some_and(|number| (least..=most).contains(&number))
    })
}

/// Whether a look may set `property` to `value`. The error is one plain sentence.
pub fn validate_look_value(property: &str, value: &str) -> std::result::Result<(), String> {
    let other = matches!(
        property,
        "color"
            | "background-color"
            | "border-color"
            | "--ornament"
            | "font-family"
            | "--font-heading"
            | "font-weight"
            | "border-style"
    );
    let lengths = lengths(property);
    if !other && lengths.is_none() {
        return Err(format!("A look cannot set {property}."));
    }
    validate_declaration(property, value)?;
    let Some((most, bounds)) = lengths else {
        return Ok(());
    };
    let words = property == "border-width";
    let parts = value.split_ascii_whitespace().collect::<Vec<_>>();
    let ok = (1..=most).contains(&parts.len())
        && parts.iter().all(|part| {
            within(part, bounds) || (words && matches!(*part, "thin" | "medium" | "thick"))
        });
    if ok {
        Ok(())
    } else {
        Err(format!("\"{value}\" is out of range for {property}."))
    }
}

/// The same for one look: only a note's can name a theme, whose own dark colors follow the app.
fn validate_value_of(
    target: LookTarget,
    dark: bool,
    property: &str,
    value: &str,
) -> std::result::Result<(), String> {
    if property != THEME {
        return validate_look_value(property, value);
    }
    if target != LookTarget::Note || dark {
        return Err("Only a note can have a theme, one for light and dark.".into());
    }
    if valid_theme_id(value) {
        Ok(())
    } else {
        Err(format!("\"{value}\" cannot name a theme."))
    }
}

// ---------------------------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------------------------

/// The looks of a `looks.json`, and what in it could not be used.
pub(crate) struct LooksFile {
    pub(crate) looks: Vec<NoteLook>,
    pub(crate) problems: Vec<String>,
}

fn refused_file() -> Error {
    Error::InvalidQuery(
        "looks.json cannot be read, so it was left as it is. Correct it first.".into(),
    )
}

fn document(source: &str) -> Option<OrderedValue> {
    let value: OrderedValue = serde_json::from_str(source.trim_start_matches(BOM)).ok()?;
    let version = value.get("version")?;
    (*version == OrderedValue::Number(1.into())).then_some(value)
}

/// Reads `looks.json`. A value that cannot be used is left out and reported, and stays in
/// the file.
pub(crate) fn parse_looks(source: &str) -> LooksFile {
    let mut found = LooksFile {
        looks: Vec::new(),
        problems: Vec::new(),
    };
    let Some(document) = document(source) else {
        found
            .problems
            .push("It is not a JSON object with \"version\": 1, so no look applies.".into());
        return found;
    };
    for target in LookTarget::ALL {
        let Some(section) = document.get(target.section()) else {
            continue;
        };
        let Some(members) = section.object() else {
            found
                .problems
                .push(format!("\"{}\" must be an object.", target.section()));
            continue;
        };
        for (name, look) in members {
            if !valid_style_tag(name) {
                found
                    .problems
                    .push(format!("\"{name}\" cannot name a look."));
                continue;
            }
            let mut read = |set: &str| {
                let mut values = Vec::new();
                for (property, value) in look
                    .get(set)
                    .and_then(OrderedValue::object)
                    .unwrap_or_default()
                {
                    let problem = match value.string() {
                        Some(value) => {
                            match validate_value_of(target, set == "dark", property, value) {
                                Ok(()) => {
                                    values.push(LookValue {
                                        property: property.clone(),
                                        value: value.to_owned(),
                                    });
                                    continue;
                                }
                                Err(problem) => problem,
                            }
                        }
                        None => format!("{property} must be text."),
                    };
                    found
                        .problems
                        .push(format!("The look \"{name}\": {problem}"));
                }
                values
            };
            let (values, dark) = (read("values"), read("dark"));
            found.looks.push(NoteLook {
                target,
                name: name.clone(),
                values,
                dark,
                by_hand: None,
            });
        }
    }
    found
}

/// `source` with `changes` made to one look. What this version does not know stays. A look
/// left with nothing is taken out.
pub(crate) fn change_looks(
    source: Option<&str>,
    target: LookTarget,
    name: &str,
    changes: &[LookChange],
) -> Result<String> {
    if !valid_style_tag(name) {
        return Err(Error::InvalidQuery(format!(
            "\"{name}\" cannot name a look. Use a lowercase letter first, then up to 31 lowercase letters, digits and hyphens."
        )));
    }
    for change in changes {
        if let Some(value) = &change.value {
            validate_value_of(target, change.dark, &change.property, value)
                .map_err(Error::InvalidQuery)?;
        }
    }
    let mut document = match source {
        Some(source) => document(source).ok_or_else(refused_file)?,
        None => OrderedValue::Object(vec![("version".into(), OrderedValue::Number(1.into()))]),
    };
    let section = target.section();
    let empty = || OrderedValue::Object(Vec::new());
    if document.get(section).is_none() {
        document
            .insert(section, empty())
            .map_err(Error::InvalidQuery)?;
    }
    let looks = document.get_mut(section).ok_or_else(refused_file)?;
    if looks.get(name).is_none() {
        looks.insert(name, empty()).map_err(|_| refused_file())?;
    }
    let look = looks.get_mut(name).ok_or_else(refused_file)?;
    for change in changes {
        let set = if change.dark { "dark" } else { "values" };
        if look.get(set).is_none() {
            look.insert(set, empty()).map_err(|_| refused_file())?;
        }
        let values = look.get_mut(set).ok_or_else(refused_file)?;
        match &change.value {
            Some(value) => {
                values
                    .insert(&change.property, OrderedValue::String(value.clone()))
                    .map_err(|_| refused_file())?;
            }
            None => {
                values.remove(&change.property);
            }
        }
    }
    for set in ["values", "dark"] {
        if look
            .get(set)
            .and_then(OrderedValue::object)
            .is_some_and(<[_]>::is_empty)
        {
            look.remove(set);
        }
    }
    if look.object().is_some_and(<[_]>::is_empty) {
        looks.remove(name);
    }
    if looks.object().is_some_and(<[_]>::is_empty) {
        document.remove(section);
    }
    encode(
        &document,
        source.is_some_and(|source| source.starts_with(BOM)),
    )
}

fn encode(document: &OrderedValue, marked: bool) -> Result<String> {
    let mut next = if marked {
        BOM.to_string()
    } else {
        String::new()
    };
    next += &serde_json::to_string_pretty(document).map_err(|_| refused_file())?;
    next.push('\n');
    if next.len() > MAX_LOOKS_BYTES {
        return Err(Error::InvalidQuery(
            "looks.json would grow past its largest size, so this change was not kept.".into(),
        ));
    }
    Ok(next)
}

/// `source` with a second copy of one look under `copy`, including what this version does not
/// know about it.
pub(crate) fn copy_look(
    source: &str,
    target: LookTarget,
    name: &str,
    copy: &str,
) -> Result<String> {
    let mut document = document(source).ok_or_else(refused_file)?;
    let looks = document
        .get_mut(target.section())
        .ok_or_else(refused_file)?;
    let look = looks.get(name).ok_or_else(refused_file)?.clone();
    looks.insert(copy, look).map_err(|_| refused_file())?;
    encode(&document, source.starts_with(BOM))
}

// ---------------------------------------------------------------------------------------------
// The stylesheet
// ---------------------------------------------------------------------------------------------

/// The look a recognized block holds, when the app can take it over.
fn movable(id: &str, status: &BlockStatus) -> Option<(LookTarget, String, Vec<LookValue>)> {
    let (target, name) = LookTarget::ALL
        .into_iter()
        .find_map(|target| Some((target, id.strip_prefix(target.prefix())?)))?;
    let BlockStatus::Recognized(model) = status else {
        return None;
    };
    let [selector] = &model.selectors[..] else {
        return None;
    };
    let fits = |declaration: &StyleDeclaration| {
        validate_look_value(&declaration.property, &declaration.value).is_ok()
    };
    (valid_style_tag(name)
        && target.is_selector(selector, name)
        && model.declarations.iter().all(fits))
    .then(|| {
        let values = model
            .declarations
            .iter()
            .map(|declaration| LookValue {
                property: declaration.property.clone(),
                value: declaration.value.clone(),
            })
            .collect();
        (target, name.to_owned(), values)
    })
}

/// The looks still kept as blocks in a stylesheet, as they would be moved.
pub(crate) fn block_looks(css: &str) -> Vec<NoteLook> {
    let mut looks = Vec::<NoteLook>::new();
    for block in read_blocks(css).blocks {
        let Some((target, name, values)) = movable(&block.id, &block.status) else {
            continue;
        };
        if !looks
            .iter()
            .any(|look| look.target == target && look.name == name)
        {
            looks.push(NoteLook {
                target,
                name,
                values,
                dark: Vec::new(),
                by_hand: None,
            });
        }
    }
    looks
}

/// What the first change does to a vault whose looks are blocks: the `looks.json` that holds
/// them, and the stylesheet without them. None when there is no block to move.
pub(crate) fn move_blocks(css: &str) -> Result<Option<(String, String)>> {
    let looks = block_looks(css);
    if looks.is_empty() {
        return Ok(None);
    }
    let mut json = None;
    let mut rest = css.to_owned();
    for look in &looks {
        let changes = look
            .values
            .iter()
            .map(|value| LookChange {
                property: value.property.clone(),
                value: Some(value.value.clone()),
                dark: false,
            })
            .collect::<Vec<_>>();
        json = Some(change_looks(
            json.as_deref(),
            look.target,
            &look.name,
            &changes,
        )?);
        let id = format!("{}{}", look.target.prefix(), look.name);
        // A file with an unpaired marker is left whole. The values in looks.json still win.
        if let Ok(next) = remove_block(&rest, &id) {
            rest = next;
        }
    }
    Ok(json.map(|json| (json, rest)))
}

/// The style tags the text of a stylesheet names, in order and once each.
fn tags_named(css: &str) -> Vec<String> {
    let mut tags = Vec::<String>::new();
    let named = ["data-style", "data-look"]
        .into_iter()
        .flat_map(|attribute| css.split(attribute).skip(1));
    for rest in named {
        let tag = rest
            .trim_start_matches([' ', '~', '|', '^', '$', '*', '=', '"', '\''])
            .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
            .next()
            .unwrap_or_default();
        if valid_style_tag(tag) && !tags.iter().any(|known| known == tag) {
            tags.push(tag.to_owned());
        }
    }
    tags
}

/// The looks there are: those of `looks.json`, or of the stylesheet's blocks while there is
/// no such file yet, then every other style tag the stylesheet names.
pub fn read_looks(json: Option<&str>, css: &str) -> Vec<NoteLook> {
    let mut looks = match json {
        Some(json) => parse_looks(json).looks,
        None => block_looks(css),
    };
    let listed = |looks: &[NoteLook], name: &str| looks.iter().any(|look| look.name == name);
    // The filtered text has no comments, so a tag named in one is not a look.
    for name in tags_named(&read_free_form_css(css).css) {
        if !listed(&looks, &name) {
            looks.extend(LookTarget::ALL.map(|target| NoteLook {
                target,
                name: name.clone(),
                values: Vec::new(),
                dark: Vec::new(),
                by_hand: Some("it is written by hand".to_owned()),
            }));
        }
    }
    looks
}

fn theme_of(look: &NoteLook) -> Option<&str> {
    look.values
        .iter()
        .find(|value| value.property == THEME)
        .map(|value| value.value.as_str())
}

fn load_named(root: &Path, id: &str) -> Option<ThemeLoad> {
    let theme = load_theme(&root.join(".notes-app/themes"), Some(id));
    theme.theme_id.is_some().then_some(theme)
}

/// The themes the looks name, each once. One that is missing or does not load is left out, and
/// its notes show the window's theme.
pub(crate) fn themes_named(root: &Path, looks: &[NoteLook]) -> Vec<ThemeLoad> {
    let ids: BTreeSet<&str> = looks.iter().filter_map(theme_of).collect();
    ids.into_iter()
        .filter_map(|id| load_named(root, id))
        .collect()
}

fn declarations(values: &[LookValue]) -> String {
    values
        .iter()
        .filter(|value| value.property != THEME)
        .map(|value| format!("  {}: {};\n", value.property, value.value))
        .collect()
}

/// A space's lists and menus need to know the surface they lie on.
fn rule_body(target: LookTarget, values: &[LookValue]) -> String {
    let surface = values
        .iter()
        .find(|value| value.property == "background-color")
        .filter(|_| target == LookTarget::Space)
        .map(|value| format!("  --space-surface: {};\n", value.value))
        .unwrap_or_default();
    declarations(values) + &surface
}

/// The CSS of the looks the app holds. Every value was checked against the list.
pub fn looks_css(looks: &[NoteLook]) -> String {
    let mut css = String::new();
    for look in looks.iter().filter(|look| look.by_hand.is_none()) {
        let selector = look.target.selector(&look.name);
        if !look.values.is_empty() {
            css += &format!(
                "{selector} {{\n{}}}\n",
                rule_body(look.target, &look.values)
            );
        }
        if !look.dark.is_empty() {
            let body = rule_body(look.target, &look.dark);
            css += &format!(":root[data-theme=\"dark\"] {selector} {{\n{body}}}\n");
            css += &format!(
                "@media (prefers-color-scheme: dark) {{\n:root:not([data-theme]) {selector} {{\n{body}}}\n}}\n"
            );
        }
    }
    with_theme_names(css)
}

// ---------------------------------------------------------------------------------------------
// Reading from the vault
// ---------------------------------------------------------------------------------------------

/// A file's text as it is on disk, or nothing when there is no file.
fn read_text(root: &Path, relative: &str, limit: usize) -> Result<Option<String>> {
    let path = root.join(relative);
    let bytes = match crate::free_form::read_bounded(&path, limit as u64) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(Error::Io { path, source }),
    };
    if bytes.len() > limit {
        return Err(Error::InvalidQuery(format!(
            "{relative} is past its largest size."
        )));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| Error::InvalidEncoding(relative.into()))
}

pub(crate) fn read_stylesheet(root: &Path) -> Result<Option<String>> {
    read_text(root, STYLESHEET_PATH, MAX_FREE_FORM_CSS_BYTES)
}

pub(crate) fn read_looks_file(root: &Path) -> Result<Option<String>> {
    read_text(root, LOOKS_PATH, MAX_LOOKS_BYTES)
}

/// A look that sets both colors can be checked. It applies either way, because a person
/// chose them, or shared them.
fn hard_to_read(look: &NoteLook) -> Option<String> {
    let set = |values: &[LookValue], property: &str| {
        values
            .iter()
            .find(|value| value.property == property)
            .map(|value| value.value.clone())
    };
    let light = (
        set(&look.values, "color"),
        set(&look.values, "background-color"),
    );
    let dark = (
        set(&look.dark, "color").or_else(|| light.0.clone()),
        set(&look.dark, "background-color").or_else(|| light.1.clone()),
    );
    [light, dark].into_iter().find_map(|(text, background)| {
        let ratio = crate::theme::hex_contrast(&text?, &background?)?;
        (ratio < 4.5).then(|| {
            format!(
                "The look \"{}\" may be hard to read: its text is {ratio:.1} to 1 against its background.",
                look.name
            )
        })
    })
}

/// What `looks.json` reports, for the diagnostics panel.
pub fn problems(root: &Path) -> Vec<String> {
    match read_looks_file(root) {
        Ok(Some(source)) => {
            let found = parse_looks(&source);
            let mut problems = found.problems;
            problems.extend(found.looks.iter().filter_map(hard_to_read));
            problems.extend(found.looks.iter().filter_map(|look| {
                let id = theme_of(look)?;
                load_named(root, id).is_none().then(|| {
                    format!(
                        "The look \"{}\" names the theme \"{id}\", which is missing or cannot be used, so its notes show the window's theme.",
                        look.name
                    )
                })
            }));
            problems
        }
        Ok(None) => Vec::new(),
        Err(error) => vec![format!("The file cannot be read now: {error}")],
    }
}

#[cfg(test)]
mod tests;
