//! Typed saved-view declarations from `.notes-app/views/*.json`.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::query::{QueryPage, QueryScope};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SavedViewKind {
    Table,
    List,
    Board,
    Tree,
    Graph,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
pub enum SavedViewSource {
    Name(String),
    Selector(SavedViewSelector),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SavedViewSelector {
    #[serde(default)]
    pub scope: Option<QueryScope>,
    pub schema: Option<String>,
    pub folder: Option<String>,
    pub tag: Option<String>,
    pub links_to: Option<String>,
    pub links_from: Option<String>,
    #[serde(rename = "where")]
    pub expression: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SavedViewSortDirection {
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum IntrinsicFileField {
    Name,
    Path,
    Modified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
pub enum SavedViewField {
    Property(String),
    File { file: IntrinsicFileField },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SavedViewSort {
    pub field: SavedViewField,
    pub dir: SavedViewSortDirection,
}

impl SavedViewSort {
    pub fn target(&self) -> SavedViewField {
        self.field.clone()
    }

    pub fn dir(&self) -> SavedViewSortDirection {
        self.dir
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SavedViewTree {
    pub predicate: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub depth: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SavedViewDrop {
    pub set: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SavedViewConnect {
    #[serde(default)]
    pub predicate: Option<String>,
    #[serde(default)]
    pub prompt_predicates: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SavedViewConnectFailureSide {
    Domain,
    Range,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SavedViewSpec {
    pub id: String,
    pub name: String,
    pub kind: SavedViewKind,
    pub source: SavedViewSource,
    #[serde(default)]
    pub fields: Vec<SavedViewField>,
    #[serde(default)]
    pub sort: Vec<SavedViewSort>,
    #[serde(default)]
    pub group_by: Option<String>,
    #[serde(default)]
    pub column_field: Option<String>,
    #[serde(default)]
    pub tree: Option<SavedViewTree>,
    #[serde(default)]
    pub edge_predicates: Vec<String>,
    #[serde(default)]
    pub rules: Vec<String>,
    #[serde(default)]
    pub on_drop: Option<SavedViewDrop>,
    #[serde(default)]
    pub on_connect: Option<SavedViewConnect>,
    /// Spatial node data is flattened into the saved view JSON (`nodes`, `edges`, `positions`).
    /// It stays out of the Host type until the canvas UI slice consumes it.
    #[serde(default, flatten)]
    #[ts(skip)]
    pub canvas: crate::graph::GraphCanvas,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SavedViewDiagnostic {
    pub path: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SavedViewRegistry {
    pub views: Vec<SavedViewSpec>,
    pub diagnostics: Vec<SavedViewDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SavedViewRequest {
    pub id: String,
    pub focused_note: Option<String>,
    pub cursor: Option<String>,
    pub page_size: u32,
    pub today: String,
    /// Internal only: view blocks are resolved from Markdown by the core before execution.
    #[serde(default, skip_deserializing, skip_serializing)]
    #[ts(skip)]
    pub view: Option<SavedViewSpec>,
    /// A panel's kept column and sort changes to a saved view (D100). The rest of the view,
    /// its `where` included, is read from disk, so no formula text comes from the renderer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub overrides: Option<SavedViewOverrides>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SavedViewOverrides {
    pub fields: Vec<SavedViewField>,
    pub sort: Vec<SavedViewSort>,
}

/// Runs a view panel from its on-disk layout declaration. The renderer sends stable IDs and
/// local column/sort overrides; the core reads the panel source, including any expression, from
/// the layout file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutPanelViewRequest {
    pub layout_id: String,
    pub panel_id: String,
    pub focused_note: Option<String>,
    pub cursor: Option<String>,
    pub page_size: u32,
    pub today: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub overrides: Option<SavedViewOverrides>,
}

/// Saves a declared layout panel as a saved view. The source stays in the layout file,
/// so the renderer sends only stable panel IDs and view presentation fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutPanelViewSaveRequest {
    pub layout_id: String,
    pub panel_id: String,
    pub id: String,
    pub name: String,
    pub fields: Vec<SavedViewField>,
    pub sort: Vec<SavedViewSort>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SavedViewGroup {
    #[ts(type = "unknown | null")]
    pub value: Option<Value>,
    pub entity_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SavedViewResult {
    pub view_id: String,
    pub fields: Vec<SavedViewField>,
    pub default_fields: Vec<SavedViewField>,
    pub available_fields: Vec<String>,
    /// Every matching row, across all pages, so a capped drawing can say how many more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub total: Option<u32>,
    pub page: QueryPage,
    pub groups: Vec<SavedViewGroup>,
    pub edges: Vec<SavedViewEdge>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SavedViewEdge {
    pub predicate: String,
    pub source: String,
    pub target: String,
    pub origins: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SavedViewDocument {
    pub view: SavedViewSpec,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SavedViewSaveRequest {
    pub view: SavedViewSpec,
    /// The hash returned by the previous read. `None` means create only.
    pub expected_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SavedViewWriteBack {
    Drop {
        view_id: String,
        note_path: String,
        base: crate::note::Revision,
        target: crate::metadata::PropertyTarget,
        #[ts(type = "unknown")]
        value: Value,
    },
    Connect {
        view_id: String,
        source_path: String,
        target_path: String,
        base: crate::note::Revision,
        target: crate::metadata::PropertyTarget,
        predicate: String,
        /// The one-value relation the caller saw and confirmed replacing (D63).
        #[serde(default)]
        #[ts(type = "unknown | null")]
        replace_of: Option<Value>,
        /// Catalog heads returned with `confirmation_required` for app storage.
        #[serde(default)]
        replace_app_revision: Option<Vec<String>>,
        /// The domain or range failures the caller saw and confirmed (D144).
        #[serde(default)]
        #[ts(optional)]
        confirmed_domain_range: Option<Vec<SavedViewConnectFailureSide>>,
    },
}

/// A view writeback result. Domain/range failures (D144) and cardinality-one connections
/// (D63) ask for confirmation in separate round trips, so the core holds no pending prompt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SavedViewWriteBackOutcome {
    Saved {
        revision: crate::note::Revision,
    },
    Conflict {
        disk: Option<crate::note::Revision>,
        reason: Option<String>,
    },
    ConfirmationRequired {
        #[ts(type = "unknown")]
        existing: Value,
        app_revision: Option<Vec<String>>,
    },
    DomainRangeConfirmationRequired {
        failed_sides: Vec<SavedViewConnectFailureSide>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SavedViewValidation {
    pub valid: bool,
    pub errors: Vec<String>,
}

impl SavedViewSpec {
    /// Fills the declared defaults for a tree view using the predicate registry.
    /// Call this after deserializing a view and before returning or running it.
    pub fn resolve_tree_defaults(&mut self, predicates: &crate::predicates::PredicateRegistry) {
        let Some(tree) = &mut self.tree else {
            return;
        };
        tree.dir.get_or_insert_with(|| "incoming".into());
        tree.depth.get_or_insert_with(|| {
            predicates
                .definitions
                .get(&tree.predicate)
                .and_then(|definition| definition.max_depth)
                .unwrap_or(12)
        });
    }

    pub fn validate(&self) -> Result<(), String> {
        if !safe_view_id(&self.id) {
            return Err("view ID must be a simple file name".into());
        }
        if self.name.trim().is_empty() {
            return Err("view name must not be empty".into());
        }
        if self.fields.len() > 64
            || self.sort.len() > 16
            || self.rules.len() > 64
            || self.edge_predicates.len() > 64
        {
            return Err("view fields, sort keys, or rules exceed their limits".into());
        }
        match &self.source {
            SavedViewSource::Name(name)
                if !["focus", "notes", "blocks"].contains(&name.as_str()) =>
            {
                return Err(
                    "view source must be focus, notes, blocks, or a selector object".into(),
                );
            }
            SavedViewSource::Selector(selector) => {
                if selector.expression.is_none()
                    && selector.schema.is_none()
                    && selector.folder.is_none()
                    && selector.tag.is_none()
                    && selector.links_to.is_none()
                    && selector.links_from.is_none()
                {
                    return Err(
                        "view selector must name a schema, folder, tag, or expression".into(),
                    );
                }
                if let Some(expression) = &selector.expression {
                    crate::formula::FormulaProgram::compile(expression)
                        .map_err(|error| format!("view source expression is invalid: {error}"))?;
                }
                if selector
                    .links_to
                    .as_deref()
                    .is_some_and(|value| value != "focus")
                    || selector
                        .links_from
                        .as_deref()
                        .is_some_and(|value| value != "focus")
                    || (selector.links_to.is_some() && selector.links_from.is_some())
                {
                    return Err(
                        "view link selectors must name only links_to or links_from focus".into(),
                    );
                }
                if selector
                    .folder
                    .as_ref()
                    .is_some_and(|folder| !safe_view_folder(folder))
                {
                    return Err("view folder must stay within the vault".into());
                }
            }
            _ => {}
        }
        if let Some(tree) = &self.tree
            && (tree.predicate.trim().is_empty()
                || tree
                    .dir
                    .as_deref()
                    .is_some_and(|dir| !["incoming", "outgoing"].contains(&dir))
                || tree.depth.is_some_and(|depth| depth == 0 || depth > 32))
        {
            return Err("tree views need a predicate, an incoming/outgoing direction, and depth from 1 to 32".into());
        }
        if self.kind == SavedViewKind::Tree && self.tree.is_none() {
            return Err("tree views need tree options".into());
        }
        if self.kind != SavedViewKind::Tree && self.tree.is_some() {
            return Err("tree options are only valid for tree views".into());
        }
        if self.kind == SavedViewKind::Board
            && self.group_by.is_none()
            && self.column_field.is_none()
        {
            return Err("board views need a group or column field".into());
        }
        for selector in &self.sort {
            if matches!(&selector.field, SavedViewField::Property(field) if field.trim().is_empty())
            {
                return Err("sort field must not be empty".into());
            }
        }
        if self
            .on_drop
            .as_ref()
            .is_some_and(|action| action.set.trim().is_empty())
        {
            return Err("on_drop set field must not be empty".into());
        }
        if let Some(connect) = &self.on_connect
            && (connect
                .predicate
                .as_deref()
                .is_some_and(|predicate| predicate.trim().is_empty())
                || (connect.predicate.is_none() && connect.prompt_predicates.is_empty()))
        {
            return Err("on_connect needs a predicate or a non-empty predicate prompt".into());
        }
        if self.kind != SavedViewKind::Graph && !self.canvas.is_empty() {
            return Err("canvas layout data is only valid for graph views".into());
        }
        self.canvas.validate()?;
        Ok(())
    }

    pub fn source_scope(&self) -> QueryScope {
        match &self.source {
            SavedViewSource::Name(name) if name == "blocks" => QueryScope::Blocks,
            SavedViewSource::Selector(selector) => selector.scope.unwrap_or(QueryScope::Notes),
            _ => QueryScope::Notes,
        }
    }

    pub fn connect_predicates(&self) -> Vec<String> {
        if let Some(connect) = &self.on_connect {
            if let Some(predicate) = &connect.predicate {
                return vec![predicate.clone()];
            }
            return connect.prompt_predicates.clone();
        }
        if self.kind == SavedViewKind::Tree {
            return self
                .tree
                .as_ref()
                .map(|tree| vec![tree.predicate.clone()])
                .unwrap_or_default();
        }
        Vec::new()
    }

    pub fn path_in(root: &Path, id: &str) -> Result<PathBuf, String> {
        if !safe_view_id(id) {
            return Err("view ID must be a simple file name".into());
        }
        Ok(root.join(".notes-app/views").join(format!("{id}.json")))
    }
}

impl SavedViewRegistry {
    pub fn load(root: &Path) -> Self {
        let predicates = crate::predicates::PredicateRegistry::load(root).unwrap_or_default();
        let directory = root.join(".notes-app/views");
        match fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Self {
                    diagnostics: vec![SavedViewDiagnostic {
                        path: ".notes-app/views".into(),
                        code: "view_directory_unsafe".into(),
                        message: "saved views must be stored in a real directory".into(),
                    }],
                    ..Self::default()
                };
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Self::default();
            }
            Err(error) => {
                return Self {
                    diagnostics: vec![SavedViewDiagnostic {
                        path: ".notes-app/views".into(),
                        code: "view_directory_unreadable".into(),
                        message: error.to_string(),
                    }],
                    ..Self::default()
                };
            }
            Ok(_) => {}
        }
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(error) => {
                return Self {
                    diagnostics: vec![SavedViewDiagnostic {
                        path: ".notes-app/views".into(),
                        code: "view_directory_unreadable".into(),
                        message: error.to_string(),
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
                    registry.diagnostics.push(SavedViewDiagnostic {
                        path: ".notes-app/views".into(),
                        code: "view_entry_unreadable".into(),
                        message: error.to_string(),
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
                    registry.diagnostics.push(SavedViewDiagnostic {
                        path: path
                            .strip_prefix(root)
                            .unwrap_or(&path)
                            .to_string_lossy()
                            .replace('\\', "/"),
                        code: "view_file_unsafe".into(),
                        message: "saved view entries must be regular files".into(),
                    });
                }
                Ok(_) => paths.push(path),
                Err(error) => registry.diagnostics.push(SavedViewDiagnostic {
                    path: path
                        .strip_prefix(root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/"),
                    code: "view_file_unreadable".into(),
                    message: error.to_string(),
                }),
            }
        }
        paths.sort();
        for path in paths {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let result = fs::read(&path)
                .map_err(|error| error.to_string())
                .and_then(|bytes| {
                    serde_json::from_slice::<SavedViewSpec>(&bytes).map_err(|e| e.to_string())
                });
            match result {
                Ok(mut view) => {
                    view.resolve_tree_defaults(&predicates);
                    let expected = path.file_stem().and_then(|name| name.to_str());
                    if expected != Some(view.id.as_str()) {
                        registry.diagnostics.push(SavedViewDiagnostic {
                            path: relative,
                            code: "view_id_mismatch".into(),
                            message: "view ID must match its file name".into(),
                        });
                    } else if let Err(message) = view.validate() {
                        registry.diagnostics.push(SavedViewDiagnostic {
                            path: relative,
                            code: "view_invalid".into(),
                            message,
                        });
                    } else {
                        registry.views.push(view);
                    }
                }
                Err(message) => registry.diagnostics.push(SavedViewDiagnostic {
                    path: relative,
                    code: "view_invalid_json".into(),
                    message,
                }),
            }
        }
        registry
            .views
            .sort_by(|left, right| left.name.cmp(&right.name).then(left.id.cmp(&right.id)));
        registry
    }

    pub fn get(&self, id: &str) -> Option<&SavedViewSpec> {
        self.views.iter().find(|view| view.id == id)
    }
}

pub fn safe_view_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id != "."
        && id != ".."
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

/// Accepts vault-relative folder selectors while rejecting path traversal and
/// platform-specific separators. `/` is the explicit whole-vault selector.
pub fn safe_view_folder(folder: &str) -> bool {
    if folder == "/" {
        return true;
    }
    if folder.trim().is_empty() || folder.contains('\\') || folder.chars().any(char::is_control) {
        return false;
    }
    let normalized = folder.trim_matches('/');
    !normalized.is_empty()
        && !normalized
            .split('/')
            .any(|component| component.is_empty() || matches!(component, "." | ".."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_valid_views_and_keeps_malformed_specs_as_diagnostics() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(".notes-app/views");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("example.json"),
            r#"{"id":"example","name":"Example","kind":"table","source":{"schema":"fixture","where":"property(\"fixture_class\") == \"fixture_value\""},"fields":["fixture_class"]}"#,
        )
        .unwrap();
        fs::write(directory.join("bad.json"), "{").unwrap();
        let registry = SavedViewRegistry::load(root.path());
        assert_eq!(registry.views.len(), 1);
        assert_eq!(registry.views[0].source_scope(), QueryScope::Notes);
        assert_eq!(registry.diagnostics.len(), 1);
    }

    #[test]
    fn graph_view_loads_canonical_positions_and_keeps_invalid_graphs_diagnostic() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(".notes-app/views");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("spatial.json"),
            r##"{"id":"spatial","name":"Spatial","kind":"graph","source":"notes","positions":{"note-canonical":{"x":12,"y":24,"width":320,"height":180}},"nodes":[{"id":"note-card","type":"file","x":12,"y":24,"width":320,"height":180,"file":"Alpha.md","canonical_id":"note-canonical"}],"edges":[]}"##,
        )
        .unwrap();
        fs::write(
            directory.join("invalid.json"),
            r#"{"id":"invalid","name":"Invalid","kind":"graph","source":"notes","nodes":[],"edges":[{"id":"dangling","fromNode":"missing","toNode":"missing"}]}"#,
        )
        .unwrap();

        let registry = SavedViewRegistry::load(root.path());
        assert_eq!(registry.views.len(), 1);
        assert_eq!(registry.diagnostics.len(), 1);
        let view = registry.get("spatial").unwrap();
        assert_eq!(view.canvas.positions["note-canonical"].x, 12);
        let saved = serde_json::to_value(view).unwrap();
        assert!(saved.get("canvas").is_none());
        assert_eq!(saved["positions"]["note-canonical"]["height"], 180);
    }

    #[test]
    fn saved_tree_defaults_use_predicate_depth_and_fall_back_to_twelve() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(".notes-app/views");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            root.path().join(".notes-app/predicates.json"),
            r#"{"contains":{"transitive":true,"max_depth":7}}"#,
        )
        .unwrap();
        fs::write(
            directory.join("bounded.json"),
            r#"{"id":"bounded","name":"Bounded","kind":"tree","source":"focus","tree":{"predicate":"contains"}}"#,
        )
        .unwrap();
        fs::write(
            directory.join("unbounded.json"),
            r#"{"id":"unbounded","name":"Unbounded","kind":"tree","source":"focus","tree":{"predicate":"related"}}"#,
        )
        .unwrap();

        let registry = SavedViewRegistry::load(root.path());
        let bounded = registry.get("bounded").unwrap().tree.as_ref().unwrap();
        assert_eq!(bounded.dir.as_deref(), Some("incoming"));
        assert_eq!(bounded.depth, Some(7));
        let unbounded = registry.get("unbounded").unwrap().tree.as_ref().unwrap();
        assert_eq!(unbounded.dir.as_deref(), Some("incoming"));
        assert_eq!(unbounded.depth, Some(12));
    }

    #[test]
    fn a_saved_views_rules_are_kept_as_written_and_must_be_strings() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(".notes-app/views");
        fs::create_dir_all(&directory).unwrap();
        let view = |id: &str, rules: &str| {
            fs::write(
                directory.join(format!("{id}.json")),
                format!(
                    r#"{{"id":"{id}","name":"N","kind":"list","source":"notes","rules":{rules}}}"#
                ),
            )
            .unwrap();
        };
        view("kept", r#"["beta","alpha","beta"]"#);
        view("refused", r#"["alpha",1]"#);

        let registry = SavedViewRegistry::load(root.path());
        let kept = registry.get("kept").unwrap();
        assert_eq!(kept.rules, ["beta", "alpha", "beta"]);
        // What a save writes reads back byte for byte.
        let written = serde_json::to_vec_pretty(kept).unwrap();
        let again: SavedViewSpec = serde_json::from_slice(&written).unwrap();
        assert_eq!(serde_json::to_vec_pretty(&again).unwrap(), written);
        assert!(registry.get("refused").is_none());
        assert!(!registry.diagnostics.is_empty());
    }

    #[test]
    fn folder_selectors_reject_traversal_and_platform_separators() {
        for folder in [
            "../Alpha",
            "Alpha/../Bravo",
            "./Alpha",
            "Alpha\\Bravo",
            "//",
        ] {
            assert!(
                !safe_view_folder(folder),
                "accepted unsafe folder {folder:?}"
            );
        }
        for folder in ["/", "Alpha", "Alpha/Bravo", "/Alpha/Bravo/"] {
            assert!(safe_view_folder(folder), "rejected safe folder {folder:?}");
        }
    }

    #[test]
    fn rejects_view_path_traversal_and_unbounded_tree_depth() {
        assert!(!safe_view_id("../outside"));
        assert!(SavedViewSpec::path_in(Path::new("vault"), "../outside").is_err());
    }

    #[test]
    fn sort_targets_use_the_nested_field_shape() {
        let sort: SavedViewSort =
            serde_json::from_str(r#"{"field":{"file":"name"},"dir":"asc"}"#).unwrap();
        assert_eq!(
            sort,
            SavedViewSort {
                field: SavedViewField::File {
                    file: IntrinsicFileField::Name,
                },
                dir: SavedViewSortDirection::Asc,
            }
        );
        assert_eq!(
            serde_json::to_value(&sort).unwrap(),
            serde_json::json!({ "field": { "file": "name" }, "dir": "asc" })
        );
        let property: SavedViewSort =
            serde_json::from_str(r#"{"field":"priority","dir":"desc"}"#).unwrap();
        assert_eq!(
            serde_json::to_value(property).unwrap(),
            serde_json::json!({ "field": "priority", "dir": "desc" })
        );
        for invalid in [
            r#"{"file":"name","dir":"asc"}"#,
            r#"{"field":"priority","file":"name","dir":"asc"}"#,
            r#"{"field":"priority","dir":"asc","other":"value"}"#,
        ] {
            assert!(
                serde_json::from_str::<SavedViewSort>(invalid).is_err(),
                "accepted {invalid}"
            );
        }
    }

    #[test]
    fn connect_predicates_support_fixed_prompt_and_tree_defaults() {
        let fixed: SavedViewSpec = serde_json::from_str(
            r#"{"id":"fixed","name":"Fixed","kind":"graph","source":"notes","on_connect":{"predicate":"relation_a"}}"#,
        )
        .unwrap();
        fixed.validate().unwrap();
        assert_eq!(fixed.connect_predicates(), ["relation_a"]);

        let prompt: SavedViewSpec = serde_json::from_str(
            r#"{"id":"prompt","name":"Prompt","kind":"graph","source":"notes","on_connect":{"prompt_predicates":["relation_a"]}}"#,
        )
        .unwrap();
        prompt.validate().unwrap();
        assert_eq!(prompt.connect_predicates(), ["relation_a"]);

        let tree: SavedViewSpec = serde_json::from_str(
            r#"{"id":"tree","name":"Tree","kind":"tree","source":"notes","tree":{"predicate":"relation_a","dir":"outgoing","depth":4}}"#,
        )
        .unwrap();
        tree.validate().unwrap();
        assert_eq!(tree.connect_predicates(), ["relation_a"]);
    }
}
