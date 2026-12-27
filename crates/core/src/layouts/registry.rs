//! Loading the vault's layout files, and reading, copying and encoding one for saving.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::directory::{layout_directory, layout_path_diagnostic};
use super::edit::apply_layout_edit;
use super::parse::{parse_layout, parse_layout_with_predicates, safe_layout_id};
use super::{
    LayoutDiagnostic, LayoutDocument, LayoutDraftEditRequest, LayoutDraftEditResult, LayoutNode,
    LayoutRegistry, MAX_LAYOUT_BYTES, OrderedLayoutValue,
};

/// Applies one core layout edit to draft text, so Rust owns structure, panel-ID
/// materialization and reader validation for every editor action.
pub fn apply_layout_draft_edit(
    request: LayoutDraftEditRequest,
) -> Result<LayoutDraftEditResult, String> {
    let bytes = request.raw_json.as_bytes();
    let edited = apply_layout_edit(bytes, &request.id, request.edit)?;
    let changed = edited != bytes;
    let raw_json = if changed {
        String::from_utf8(edited).map_err(|_| "edited layout is not valid UTF-8".to_string())?
    } else {
        request.raw_json
    };
    Ok(LayoutDraftEditResult { raw_json, changed })
}

/// A missing file names no layout. A name of a layout that is not there opens the built-in one.
pub(super) fn default_layout(root: &Path) -> Result<Option<String>, LayoutDiagnostic> {
    #[derive(Deserialize)]
    struct Named {
        default: String,
    }
    let invalid = |message: &str| LayoutDiagnostic {
        path: ".notes-app/layouts.json".into(),
        code: "layout_default_invalid".into(),
        message: message.into(),
    };
    let path = root.join(".notes-app/layouts.json");
    let found = match fs::symlink_metadata(&path) {
        Ok(found) => found,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(invalid("Could not read the default layout.")),
    };
    if !found.is_file() || found.len() > 4096 {
        return Err(invalid(
            "The default layout file is not a small regular file.",
        ));
    }
    let bytes = fs::read(&path).map_err(|_| invalid("Could not read the default layout."))?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice::<Named>(super::parse::without_bom(bytes))
        .map(|named| Some(named.default))
        .map_err(|_| invalid("Expected {\"default\": \"<layout id>\"}."))
}

impl LayoutRegistry {
    pub fn load(root: &Path) -> Self {
        let mut registry = Self::load_files(root);
        match default_layout(root) {
            Ok(default) => registry.default = default,
            Err(diagnostic) => registry.diagnostics.push(diagnostic),
        }
        registry
    }

    fn load_files(root: &Path) -> Self {
        let directory = match layout_directory(root) {
            Ok(Some(directory)) => directory,
            Ok(None) => return Self::default(),
            Err(diagnostic) => {
                return Self {
                    diagnostics: vec![diagnostic],
                    ..Self::default()
                };
            }
        };
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Self::default();
            }
            Err(error) => {
                return Self {
                    diagnostics: vec![LayoutDiagnostic {
                        path: ".notes-app/layouts".into(),
                        code: "layout_directory_unreadable".into(),
                        message: format!("Could not read layout directory: {error}"),
                    }],
                    ..Self::default()
                };
            }
        };

        let mut registry = Self::default();
        let mut paths = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    registry.diagnostics.push(LayoutDiagnostic {
                        path: ".notes-app/layouts".into(),
                        code: "layout_entry_unreadable".into(),
                        message: format!("Could not read a layout directory entry: {error}"),
                    });
                    continue;
                }
            };
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                continue;
            }
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                    registry.diagnostics.push(layout_path_diagnostic(
                        root,
                        &path,
                        "layout_file_unsafe",
                        "Layout entries must be regular files.",
                    ));
                }
                Ok(_) => paths.push(path),
                Err(error) => registry.diagnostics.push(layout_path_diagnostic(
                    root,
                    &path,
                    "layout_file_unreadable",
                    &format!("Could not inspect layout file: {error}"),
                )),
            }
        }
        paths.sort();

        for path in paths {
            let Some(id) = path.file_stem().and_then(|name| name.to_str()) else {
                registry.diagnostics.push(layout_path_diagnostic(
                    root,
                    &path,
                    "layout_file_name_invalid",
                    "Layout file name must be valid UTF-8.",
                ));
                continue;
            };
            match read_layout(root, id) {
                Ok(layout) => registry.layouts.push(layout),
                Err(message) => registry.diagnostics.push(layout_path_diagnostic(
                    root,
                    &path,
                    "layout_file_invalid",
                    &message,
                )),
            }
        }
        registry
            .layouts
            .sort_by(|left, right| left.spec.id.cmp(&right.spec.id));
        let view_names = crate::views::SavedViewRegistry::load(root)
            .views
            .into_iter()
            .map(|view| (view.id, view.name))
            .collect::<std::collections::HashMap<_, _>>();
        for layout in &mut registry.layouts {
            apply_saved_view_names(&mut layout.spec.root, &view_names);
            for dock in &mut layout.spec.docks {
                apply_saved_view_names(&mut dock.root, &view_names);
            }
        }
        registry
    }

    pub fn get(&self, id: &str) -> Option<&LayoutDocument> {
        self.layouts.iter().find(|layout| layout.spec.id == id)
    }
}

pub(super) fn apply_saved_view_names(
    node: &mut LayoutNode,
    names: &std::collections::HashMap<String, String>,
) {
    match node {
        LayoutNode::Split { children, .. } => {
            for child in children {
                apply_saved_view_names(&mut child.node, names);
            }
        }
        LayoutNode::Tabs { panels, .. } => {
            for panel in panels {
                let has_name = panel
                    .raw()
                    .as_object()
                    .is_some_and(|raw| raw.contains_key("name"));
                if has_name {
                    continue;
                }
                let Some(view_id) = panel.referenced_view_id() else {
                    continue;
                };
                if let Some(name) = names.get(view_id) {
                    panel.set_name(name.clone());
                }
            }
        }
        LayoutNode::Placeholder { .. } => {}
    }
}

/// Reads one layout file's exact bytes, with the same safety and size checks as the reader.
pub(crate) fn read_layout_bytes(root: &Path, id: &str) -> Result<Vec<u8>, String> {
    if !safe_layout_id(id) {
        return Err("layout ID must be a simple file name".into());
    }
    let directory = layout_directory(root)
        .map_err(|diagnostic| diagnostic.message)?
        .ok_or_else(|| "layout file is missing".to_string())?;
    let path = directory.join(format!("{id}.json"));
    let metadata = fs::symlink_metadata(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "layout file is missing".to_string()
        } else {
            format!("Could not inspect layout file: {error}")
        }
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err("layout entries must be regular files".into());
    }
    if metadata.len() > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    fs::File::open(&path)
        .and_then(|file| file.take(MAX_LAYOUT_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Could not read layout file: {error}"))?;
    if bytes.len() as u64 > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    Ok(bytes)
}

pub fn read_layout(root: &Path, id: &str) -> Result<LayoutDocument, String> {
    let bytes = read_layout_bytes(root, id)?;
    let predicates = crate::predicates::PredicateRegistry::load(root).unwrap_or_default();
    let mut layout = parse_layout_with_predicates(&bytes, id, &predicates)?;
    let view_names = crate::views::SavedViewRegistry::load(root)
        .views
        .into_iter()
        .map(|view| (view.id, view.name))
        .collect::<std::collections::HashMap<_, _>>();
    apply_saved_view_names(&mut layout.spec.root, &view_names);
    for dock in &mut layout.spec.docks {
        apply_saved_view_names(&mut dock.root, &view_names);
    }
    Ok(layout)
}

pub fn encode_layout_for_save(id: &str, raw: &Value) -> Result<(LayoutDocument, Vec<u8>), String> {
    if !safe_layout_id(id) {
        return Err("layout ID must be a simple file name".into());
    }
    let mut bytes = serde_json::to_vec_pretty(raw)
        .map_err(|error| format!("layout JSON could not be encoded: {error}"))?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    let document = parse_layout(&bytes, id)?;
    if document.read_only {
        return Err("a layout with a newer format cannot be rewritten".into());
    }
    Ok((document, bytes))
}

/// Calls `each` on the name of every look a layout gives a space, dock or piece.
fn each_look(value: &mut OrderedLayoutValue, each: &mut dyn FnMut(&mut String)) {
    if let Some(values) = value.array_mut() {
        values.iter_mut().for_each(|value| each_look(value, each));
    } else if let Some(members) = value.object_mut() {
        for (key, member) in members {
            match member {
                OrderedLayoutValue::String(name) if key == "look" => each(name),
                member => each_look(member, each),
            }
        }
    }
}

/// The names of the looks a layout file uses.
pub fn layout_looks(bytes: &[u8]) -> Result<BTreeSet<String>, String> {
    let mut raw = serde_json::from_slice::<OrderedLayoutValue>(super::parse::without_bom(bytes))
        .map_err(|error| format!("layout JSON is invalid: {error}"))?;
    let mut found = BTreeSet::new();
    each_look(&mut raw, &mut |name| {
        found.insert(name.clone());
    });
    Ok(found)
}

/// Produces the bytes for a new layout based on an existing declaration. A `theme` replaces the
/// one it names, and `looks` renames the looks it uses.
pub fn copy_layout(
    bytes: &[u8],
    source_id: &str,
    new_id: &str,
    name: Option<&str>,
    theme: Option<&str>,
    looks: &BTreeMap<String, String>,
) -> Result<Vec<u8>, String> {
    let original = parse_layout(bytes, source_id)?;
    if original.read_only {
        return Err("a layout with a newer format cannot be copied".into());
    }
    if !safe_layout_id(new_id) || new_id == source_id {
        return Err("a copied layout needs a new simple ID".into());
    }
    let mut raw = serde_json::from_slice::<OrderedLayoutValue>(super::parse::without_bom(bytes))
        .map_err(|error| format!("layout JSON is invalid: {error}"))?;
    raw.insert("id", OrderedLayoutValue::String(new_id.into()))?;
    match name {
        Some(name) => {
            raw.insert("name", OrderedLayoutValue::String(name.into()))?;
        }
        None => {
            raw.remove("name");
        }
    }
    if let Some(theme) = theme {
        raw.insert("theme", OrderedLayoutValue::String(theme.into()))?;
    }
    each_look(&mut raw, &mut |look| {
        if let Some(renamed) = looks.get(look.as_str()) {
            look.clone_from(renamed);
        }
    });
    let mut copied = serde_json::to_vec_pretty(&raw)
        .map_err(|error| format!("layout JSON could not be encoded: {error}"))?;
    copied.push(b'\n');
    if copied.len() as u64 > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    parse_layout(&copied, new_id)?;
    Ok(copied)
}
