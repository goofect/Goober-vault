//! Canvas views (W6): moving, adding and removing cards, and Obsidian `.canvas` import and
//! export (REQ-COL-04). The renderer never sends a view spec; it names cards and coordinates, and
//! the core edits the view file, keeping everything else in it.

use super::*;

/// The size of a new note card and a new text card, as Obsidian draws them.
const NOTE_CARD_SIZE: (i64, i64) = (400, 400);
const TEXT_CARD_SIZE: (i64, i64) = (260, 120);

impl VaultSession {
    /// Moves canvas cards and saves the view. A file that changed since `expected_hash` was
    /// read conflicts instead of being replaced.
    pub fn save_canvas_moves(
        &self,
        request: crate::views::CanvasMoveRequest,
    ) -> Result<crate::views::SavedViewDocument> {
        self.edit_canvas_view(&request.view_id, &request.expected_hash, |document| {
            crate::graph::move_canvas_cards(document, &request.moves)
        })
    }

    /// Adds and removes canvas cards. A note card gets the note's canonical identity when the
    /// note has one, so it follows renames; otherwise it keeps the path.
    pub fn save_canvas_edits(
        &self,
        request: crate::views::CanvasEditRequest,
    ) -> Result<crate::views::SavedViewDocument> {
        let mut cards = Vec::with_capacity(request.add.len());
        for add in &request.add {
            cards.push(self.new_canvas_card(add)?);
        }
        self.edit_canvas_view(&request.view_id, &request.expected_hash, |document| {
            for edit in &request.texts {
                crate::graph::set_canvas_card_text(document, &edit.node_id, &edit.text)?;
            }
            for node_id in &request.remove {
                crate::graph::remove_canvas_card(document, node_id)?;
            }
            for card in &cards {
                crate::graph::add_canvas_card(document, card)?;
            }
            Ok(())
        })
    }

    /// Imports Obsidian JSON Canvas text as a new canvas view. File cards that name an
    /// indexed note are bound to its identity; the rest keep their paths. Never replaces a
    /// view: a taken ID gets a numbered one.
    pub fn import_canvas(&self, name: &str, text: &str) -> Result<crate::views::SavedViewDocument> {
        self.writable()?;
        let parsed: crate::graph::GraphCanvas =
            serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|error| Error::InvalidQuery(format!("invalid JSON Canvas: {error}")))?;
        let mut canonical_ids = BTreeMap::new();
        for node in &parsed.nodes {
            let (Some(file), None) = (node.file.as_deref(), node.subpath.as_deref()) else {
                continue;
            };
            if let Some(id) = self.note_identity_id(file)?.filter(|id| id != file) {
                canonical_ids.insert(
                    crate::graph::CanvasFileReference {
                        file: file.to_owned(),
                        subpath: None,
                    },
                    id,
                );
            }
        }
        let canvas = crate::graph::import_obsidian_canvas(text, &canonical_ids)
            .map_err(Error::InvalidQuery)?;
        let base = canvas_view_id(name);
        let mut attempt = 1;
        loop {
            let id = if attempt == 1 {
                base.clone()
            } else {
                format!("{base}-{attempt}")
            };
            let view = crate::views::SavedViewSpec {
                id,
                name: if name.trim().is_empty() {
                    "Canvas".into()
                } else {
                    name.trim().to_owned()
                },
                kind: crate::views::SavedViewKind::Graph,
                source: crate::views::SavedViewSource::Name("notes".into()),
                fields: Vec::new(),
                sort: Vec::new(),
                group_by: None,
                column_field: None,
                tree: None,
                edge_predicates: Vec::new(),
                rules: Vec::new(),
                on_drop: None,
                on_connect: None,
                lens: None,
                canvas: canvas.clone(),
            };
            match self.save_saved_view(crate::views::SavedViewSaveRequest {
                view,
                expected_hash: None,
            }) {
                Err(Error::StalePlan(_)) if attempt < 100 => attempt += 1,
                result => return result,
            }
        }
    }

    /// Exports a canvas view as Obsidian JSON Canvas into a new `.canvas` file at the vault
    /// root, with every bound card pointing at its note's current path. Never replaces a
    /// file. Returns the path written.
    pub fn export_canvas(&self, view_id: &str) -> Result<String> {
        self.writable()?;
        let document = self.read_saved_view(view_id)?;
        if document.view.kind != crate::views::SavedViewKind::Graph {
            return Err(Error::InvalidQuery(format!(
                "saved view '{view_id}' is not a canvas"
            )));
        }
        let mut references = BTreeMap::new();
        for node in &document.view.canvas.nodes {
            let Some(id) = node.canonical_id.as_deref() else {
                continue;
            };
            if references.contains_key(id) {
                continue;
            }
            if let Some(path) = self.note_identity_path(id)? {
                references.insert(
                    id.to_owned(),
                    crate::graph::CanvasFileReference {
                        file: path,
                        subpath: node.subpath.clone(),
                    },
                );
            } else if let Some(path) = self.block_identity_path(id)? {
                let subpath = node.subpath.clone().unwrap_or_else(|| format!("#^{id}"));
                references.insert(
                    id.to_owned(),
                    crate::graph::CanvasFileReference {
                        file: path,
                        subpath: Some(subpath),
                    },
                );
            }
        }
        let mut text = crate::graph::export_obsidian_canvas(&document.view.canvas, &references)
            .map_err(Error::InvalidQuery)?;
        text.push('\n');
        let _save = self.shared.save_lock.lock().unwrap();
        let name = format!("{}.canvas", canvas_file_stem(&document.view.name, view_id));
        let created = ops::create_free_file(&self.shared.root, &name, text.as_bytes())?;
        self.enqueue(Job::Saved);
        Ok(created)
    }

    fn new_canvas_card(
        &self,
        add: &crate::views::CanvasCardAdd,
    ) -> Result<crate::graph::CanvasNode> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let blank = |kind, x, y, (width, height): (i64, i64)| crate::graph::CanvasNode {
            id: id.clone(),
            kind,
            x,
            y,
            width,
            height,
            color: None,
            file: None,
            subpath: None,
            text: None,
            url: None,
            label: None,
            background: None,
            background_style: None,
            canonical_id: None,
            extra: BTreeMap::new(),
        };
        Ok(match add {
            crate::views::CanvasCardAdd::Note { path, x, y } => {
                let vault = self.vault();
                if !vault
                    .lookup(path)
                    .is_ok_and(|entry| entry.kind == EntryKind::Note)
                {
                    return Err(Error::InvalidQuery(format!(
                        "'{path}' is not a note in this vault"
                    )));
                }
                let mut card = blank(crate::graph::CanvasNodeKind::File, *x, *y, NOTE_CARD_SIZE);
                card.file = Some(path.clone());
                card.canonical_id = self.note_identity_id(path)?.filter(|id| id != path);
                card
            }
            crate::views::CanvasCardAdd::Text { text, x, y } => {
                let mut card = blank(crate::graph::CanvasNodeKind::Text, *x, *y, TEXT_CARD_SIZE);
                card.text = Some(text.clone());
                card
            }
        })
    }

    /// Reads a canvas view file, checks its hash, applies `edit` to its JSON, checks the
    /// result is a valid view, and replaces the file atomically. Nothing is written when
    /// any step fails.
    fn edit_canvas_view(
        &self,
        view_id: &str,
        expected_hash: &str,
        edit: impl FnOnce(&mut Value) -> std::result::Result<(), String>,
    ) -> Result<crate::views::SavedViewDocument> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let path = crate::views::SavedViewSpec::path_in(&self.shared.root, view_id)
            .map_err(Error::InvalidQuery)?;
        saved_view_directory(&self.shared.root, false)?;
        let old_bytes = saved_view_file(&path)?;
        if saved_view_hash(&old_bytes) != expected_hash {
            return Err(Error::StalePlan(format!(
                "saved view '{view_id}' changed since it was read"
            )));
        }
        let mut document: Value =
            serde_json::from_slice(crate::source_offset::without_bom(&old_bytes))
                .map_err(|error| Error::InvalidQuery(format!("saved view '{view_id}': {error}")))?;
        if document.get("kind").and_then(Value::as_str) != Some("graph") {
            return Err(Error::InvalidQuery(format!(
                "saved view '{view_id}' is not a canvas"
            )));
        }
        edit(&mut document).map_err(Error::InvalidQuery)?;
        let view: crate::views::SavedViewSpec = serde_json::from_value(document.clone())
            .map_err(|error| Error::InvalidQuery(error.to_string()))?;
        view.validate().map_err(Error::InvalidQuery)?;
        let mut bytes = serde_json::to_vec_pretty(&document)
            .map_err(|error| Error::InvalidQuery(error.to_string()))?;
        bytes.push(b'\n');
        if crate::note::write_atomic(&path, &bytes, expected_hash)
            .map_err(|source| crate::note::write_error(&path, source))?
            .is_some()
        {
            return Err(Error::StalePlan(format!(
                "saved view '{view_id}' changed while it was being saved"
            )));
        }
        Ok(crate::views::SavedViewDocument {
            view,
            hash: saved_view_hash(&bytes),
        })
    }
}

/// A saved-view ID from a canvas name: letters, digits, `-` and `_`, at most 64 characters.
fn canvas_view_id(name: &str) -> String {
    let mut id: String = name
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    id = id.trim_matches('-').chars().take(64).collect();
    if id.is_empty() { "canvas".into() } else { id }
}

/// A file name stem from a view's name, with characters that are not safe in a file name
/// replaced; the view ID when nothing is left.
fn canvas_file_stem(name: &str, view_id: &str) -> String {
    let stem: String = name
        .trim()
        .chars()
        .map(|character| {
            if character.is_control() || "/\\:*?\"<>|#^[]".contains(character) {
                '-'
            } else {
                character
            }
        })
        .collect();
    let stem = stem.trim_matches(|character: char| character == '.' || character.is_whitespace());
    if stem.is_empty() {
        view_id.to_owned()
    } else {
        stem.to_owned()
    }
}
