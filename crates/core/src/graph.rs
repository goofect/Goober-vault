//! Spatial graph data stored with saved views and interoperable with JSON Canvas.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CanvasPosition {
    #[ts(type = "number")]
    pub x: i64,
    #[ts(type = "number")]
    pub y: i64,
    #[ts(type = "number")]
    pub width: i64,
    #[ts(type = "number")]
    pub height: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum CanvasNodeKind {
    Text,
    File,
    Link,
    Group,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CanvasNode {
    pub id: String,
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub kind: CanvasNodeKind,
    #[ts(type = "number")]
    pub x: i64,
    #[ts(type = "number")]
    pub y: i64,
    #[ts(type = "number")]
    pub width: i64,
    #[ts(type = "number")]
    pub height: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub subpath: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub background: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "backgroundStyle"
    )]
    #[ts(optional, rename = "backgroundStyle")]
    pub background_style: Option<String>,
    /// The catalog identity for a file card that resolves to a note or block.
    /// JSON Canvas itself carries a path, so this stays in the saved view only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub canonical_id: Option<String>,
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CanvasEdge {
    pub id: String,
    #[serde(rename = "fromNode")]
    #[ts(rename = "fromNode")]
    pub from_node: String,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "fromSide")]
    #[ts(optional, rename = "fromSide")]
    pub from_side: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "fromEnd")]
    #[ts(optional, rename = "fromEnd")]
    pub from_end: Option<String>,
    #[serde(rename = "toNode")]
    #[ts(rename = "toNode")]
    pub to_node: String,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "toSide")]
    #[ts(optional, rename = "toSide")]
    pub to_side: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "toEnd")]
    #[ts(optional, rename = "toEnd")]
    pub to_end: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CanvasFileReference {
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct GraphCanvas {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<CanvasNode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<CanvasEdge>,
    /// Coordinates for note and block cards, indexed by their stable catalog ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub positions: BTreeMap<String, CanvasPosition>,
}

impl CanvasPosition {
    fn from_node(node: &CanvasNode) -> Self {
        Self {
            x: node.x,
            y: node.y,
            width: node.width,
            height: node.height,
        }
    }

    fn apply_to(self, node: &mut CanvasNode) {
        node.x = self.x;
        node.y = self.y;
        node.width = self.width;
        node.height = self.height;
    }

    fn validate(self) -> Result<(), String> {
        if self.width <= 0 || self.height <= 0 {
            return Err("canvas positions need positive width and height".into());
        }
        Ok(())
    }
}

impl GraphCanvas {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty() && self.positions.is_empty()
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        let mut node_ids = BTreeSet::new();
        for node in &self.nodes {
            if node.id.trim().is_empty() || !ids.insert(node.id.as_str()) {
                return Err("canvas node IDs must be non-empty and unique".into());
            }
            node_ids.insert(node.id.as_str());
            CanvasPosition::from_node(node).validate()?;
            if let Some(canonical_id) = node.canonical_id.as_deref()
                && (canonical_id.trim().is_empty() || node.kind != CanvasNodeKind::File)
            {
                return Err("only file cards may name a canonical note or block ID".into());
            }
            match node.kind {
                CanvasNodeKind::Text if node.text.is_none() => {
                    return Err(format!(
                        "text card '{}' is missing its Markdown text",
                        node.id
                    ));
                }
                CanvasNodeKind::File if node.file.as_deref().is_none_or(str::is_empty) => {
                    return Err(format!("file card '{}' is missing its path", node.id));
                }
                CanvasNodeKind::Link if node.url.as_deref().is_none_or(str::is_empty) => {
                    return Err(format!("link card '{}' is missing its URL", node.id));
                }
                CanvasNodeKind::Group
                    if node
                        .background_style
                        .as_deref()
                        .is_some_and(|style| !["cover", "ratio", "repeat"].contains(&style)) =>
                {
                    return Err(format!(
                        "group card '{}' has an invalid background style",
                        node.id
                    ));
                }
                _ => {}
            }
            if node
                .subpath
                .as_deref()
                .is_some_and(|subpath| !subpath.starts_with('#'))
            {
                return Err(format!("file card '{}' has an invalid subpath", node.id));
            }
        }
        for (canonical_id, position) in &self.positions {
            if canonical_id.trim().is_empty() {
                return Err("canvas position keys must be canonical note or block IDs".into());
            }
            position.validate()?;
        }
        for edge in &self.edges {
            if edge.id.trim().is_empty() || !ids.insert(edge.id.as_str()) {
                return Err("canvas node and edge IDs must be non-empty and unique".into());
            }
            if !node_ids.contains(edge.from_node.as_str())
                || !node_ids.contains(edge.to_node.as_str())
            {
                return Err(format!(
                    "canvas edge '{}' references a missing node",
                    edge.id
                ));
            }
            for side in [edge.from_side.as_deref(), edge.to_side.as_deref()]
                .into_iter()
                .flatten()
            {
                if !["top", "right", "bottom", "left"].contains(&side) {
                    return Err(format!("canvas edge '{}' has an invalid side", edge.id));
                }
            }
            for end in [edge.from_end.as_deref(), edge.to_end.as_deref()]
                .into_iter()
                .flatten()
            {
                if !["none", "arrow"].contains(&end) {
                    return Err(format!("canvas edge '{}' has an invalid endpoint", edge.id));
                }
            }
        }
        Ok(())
    }
}

/// Parses a JSON Canvas file and attaches known file references to catalog identities.
/// File cards that do not resolve stay intact as ordinary path-based cards.
pub fn import_obsidian_canvas(
    input: &str,
    canonical_ids: &BTreeMap<CanvasFileReference, String>,
) -> Result<GraphCanvas, String> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut canvas = serde_json::from_str::<GraphCanvas>(input)
        .map_err(|error| format!("invalid JSON Canvas: {error}"))?;
    canvas.positions.clear();
    for node in &mut canvas.nodes {
        node.canonical_id = None;
        if node.kind == CanvasNodeKind::File
            && let Some(file) = node.file.as_deref()
        {
            let reference = CanvasFileReference {
                file: file.to_owned(),
                subpath: node.subpath.clone(),
            };
            node.canonical_id = canonical_ids.get(&reference).cloned();
        }
    }

    let mut target_counts = HashMap::<&str, usize>::new();
    for node in &canvas.nodes {
        if let Some(canonical_id) = node.canonical_id.as_deref() {
            *target_counts.entry(canonical_id).or_default() += 1;
        }
    }
    for node in &canvas.nodes {
        if let Some(canonical_id) = node.canonical_id.as_deref()
            && target_counts.get(canonical_id) == Some(&1)
        {
            canvas
                .positions
                .insert(canonical_id.to_owned(), CanvasPosition::from_node(node));
        }
    }
    canvas.validate()?;
    Ok(canvas)
}

/// Exports a saved graph layout to JSON Canvas, resolving canonical note and block IDs to
/// their current vault paths so a rename does not leave a stale file reference.
pub fn export_obsidian_canvas(
    canvas: &GraphCanvas,
    file_references: &BTreeMap<String, CanvasFileReference>,
) -> Result<String, String> {
    canvas.validate()?;
    let mut exported = canvas.clone();
    let mut target_counts = HashMap::<String, usize>::new();
    for node in &exported.nodes {
        if let Some(canonical_id) = node.canonical_id.as_deref() {
            *target_counts.entry(canonical_id.to_owned()).or_default() += 1;
        }
    }
    for node in &mut exported.nodes {
        if let Some(canonical_id) = node.canonical_id.clone() {
            if target_counts.get(&canonical_id) == Some(&1)
                && let Some(position) = exported.positions.get(&canonical_id).copied()
            {
                position.apply_to(node);
            }
            if let Some(reference) = file_references.get(&canonical_id) {
                if reference.file.is_empty()
                    || reference
                        .subpath
                        .as_deref()
                        .is_some_and(|subpath| !subpath.starts_with('#'))
                {
                    return Err(format!(
                        "canonical file reference '{canonical_id}' is invalid"
                    ));
                }
                node.file = Some(reference.file.clone());
                node.subpath = reference.subpath.clone();
            }
        }
        node.canonical_id = None;
    }
    exported.positions.clear();
    serde_json::to_string_pretty(&exported)
        .map_err(|error| format!("could not serialize JSON Canvas: {error}"))
}

/// One card moved on a canvas: its new top-left corner in canvas coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CanvasCardMove {
    pub node_id: String,
    #[ts(type = "number")]
    pub x: i64,
    #[ts(type = "number")]
    pub y: i64,
}

/// Moves canvas cards (W6) in a saved view's JSON, changing nothing but coordinates.
///
/// A file card whose canonical note or block ID is on no other card keeps its coordinates in
/// `positions`, keyed by that ID, so a rename never loses them; its size comes from the
/// position it had, or from the card. Every other card keeps them on the card itself.
pub fn move_canvas_cards(document: &mut Value, moves: &[CanvasCardMove]) -> Result<(), String> {
    let nodes = document
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or("the saved view has no canvas cards")?;
    let mut canonical_counts = HashMap::<String, usize>::new();
    for node in nodes {
        if let Some(canonical_id) = node.get("canonical_id").and_then(Value::as_str) {
            *canonical_counts.entry(canonical_id.to_owned()).or_default() += 1;
        }
    }
    // Check every move first, so a bad one leaves the document unchanged.
    let mut seen = BTreeSet::new();
    for card in moves {
        if !seen.insert(card.node_id.as_str()) {
            return Err(format!("canvas card '{}' is moved twice", card.node_id));
        }
        if !nodes
            .iter()
            .any(|node| node.get("id").and_then(Value::as_str) == Some(card.node_id.as_str()))
        {
            return Err(format!("canvas card '{}' is missing", card.node_id));
        }
    }
    let mut position_moves = Vec::new();
    for card in moves {
        let nodes = document
            .get_mut("nodes")
            .and_then(Value::as_array_mut)
            .ok_or("the saved view has no canvas cards")?;
        let node = nodes
            .iter_mut()
            .find(|node| node.get("id").and_then(Value::as_str) == Some(card.node_id.as_str()))
            .ok_or_else(|| format!("canvas card '{}' is missing", card.node_id))?;
        let canonical_id = node
            .get("canonical_id")
            .and_then(Value::as_str)
            .filter(|id| canonical_counts.get(*id) == Some(&1))
            .map(str::to_owned);
        match canonical_id {
            Some(canonical_id) => {
                let size = |key: &str| node.get(key).cloned().unwrap_or(Value::Null);
                position_moves.push((canonical_id, card.x, card.y, size("width"), size("height")));
            }
            None => {
                let object = node
                    .as_object_mut()
                    .ok_or_else(|| format!("canvas card '{}' is not an object", card.node_id))?;
                object.insert("x".into(), card.x.into());
                object.insert("y".into(), card.y.into());
            }
        }
    }
    if position_moves.is_empty() {
        return Ok(());
    }
    let object = document
        .as_object_mut()
        .ok_or("the saved view is not a JSON object")?;
    let positions = object
        .entry("positions")
        .or_insert_with(|| Value::Object(Default::default()))
        .as_object_mut()
        .ok_or("canvas positions must be an object")?;
    for (canonical_id, x, y, width, height) in position_moves {
        let entry = positions
            .entry(canonical_id)
            .or_insert_with(|| serde_json::json!({ "width": width, "height": height }));
        let entry = entry
            .as_object_mut()
            .ok_or("a canvas position must be an object")?;
        entry.insert("x".into(), x.into());
        entry.insert("y".into(), y.into());
    }
    Ok(())
}

/// Adds a card to a saved view's JSON (W6). Its ID must be new.
pub fn add_canvas_card(document: &mut Value, node: &CanvasNode) -> Result<(), String> {
    let object = document
        .as_object_mut()
        .ok_or("the saved view is not a JSON object")?;
    let nodes = object
        .entry("nodes")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or("canvas cards must be a list")?;
    if nodes
        .iter()
        .any(|existing| existing.get("id").and_then(Value::as_str) == Some(node.id.as_str()))
    {
        return Err(format!("canvas card '{}' already exists", node.id));
    }
    nodes.push(serde_json::to_value(node).map_err(|error| error.to_string())?);
    Ok(())
}

/// Replaces a text card's text in a saved view's JSON, changing nothing else.
pub fn set_canvas_card_text(document: &mut Value, node_id: &str, text: &str) -> Result<(), String> {
    let node = document
        .get_mut("nodes")
        .and_then(Value::as_array_mut)
        .ok_or("the saved view has no canvas cards")?
        .iter_mut()
        .find(|node| node.get("id").and_then(Value::as_str) == Some(node_id))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("canvas card '{node_id}' is missing"))?;
    if node.get("type").and_then(Value::as_str) != Some("text") {
        return Err(format!("canvas card '{node_id}' is not a text card"));
    }
    node.insert("text".into(), text.into());
    Ok(())
}

/// Removes a card from a saved view's JSON (W6), with the JSON Canvas edges that end on it,
/// and its stored position once no other card shows the same note or block. The note or
/// block itself is not touched.
pub fn remove_canvas_card(document: &mut Value, node_id: &str) -> Result<(), String> {
    let object = document
        .as_object_mut()
        .ok_or("the saved view is not a JSON object")?;
    let nodes = object
        .get_mut("nodes")
        .and_then(Value::as_array_mut)
        .ok_or("the saved view has no canvas cards")?;
    let index = nodes
        .iter()
        .position(|node| node.get("id").and_then(Value::as_str) == Some(node_id))
        .ok_or_else(|| format!("canvas card '{node_id}' is missing"))?;
    let removed = nodes.remove(index);
    let canonical_id = removed.get("canonical_id").and_then(Value::as_str);
    let still_shown = canonical_id.is_some_and(|id| {
        nodes
            .iter()
            .any(|node| node.get("canonical_id").and_then(Value::as_str) == Some(id))
    });
    if let Some(edges) = object.get_mut("edges").and_then(Value::as_array_mut) {
        edges.retain(|edge| {
            edge.get("fromNode").and_then(Value::as_str) != Some(node_id)
                && edge.get("toNode").and_then(Value::as_str) != Some(node_id)
        });
    }
    if let (Some(canonical_id), false) = (canonical_id, still_shown)
        && let Some(positions) = object.get_mut("positions").and_then(Value::as_object_mut)
    {
        positions.remove(canonical_id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn imports_and_exports_json_canvas_with_canonical_positions() {
        let source = r##"{
          "nodes": [
            {"id":"text-card","type":"text","x":0,"y":1,"width":300,"height":200,"text":"**Alpha**","customNode":{"keep":true}},
            {"id":"file-card","type":"file","x":20,"y":30,"width":400,"height":240,"file":"Alpha.md","subpath":"#^part"},
            {"id":"link-card","type":"link","x":50,"y":60,"width":200,"height":100,"url":"https://example.test"},
            {"id":"group-card","type":"group","x":70,"y":80,"width":500,"height":400,"label":"Group"}
          ],
          "edges": [
            {"id":"edge-one","fromNode":"text-card","toNode":"file-card","fromSide":"right","toEnd":"arrow","label":"related","customEdge":7}
          ]
        }"##;
        let references = BTreeMap::from([(
            CanvasFileReference {
                file: "Alpha.md".into(),
                subpath: Some("#^part".into()),
            },
            "block-canonical".to_owned(),
        )]);

        let layout = import_obsidian_canvas(source, &references).unwrap();
        assert_eq!(layout.nodes.len(), 4);
        assert_eq!(layout.edges.len(), 1);
        assert_eq!(
            layout.nodes[1].canonical_id.as_deref(),
            Some("block-canonical")
        );
        assert_eq!(
            layout.positions.get("block-canonical"),
            Some(&CanvasPosition {
                x: 20,
                y: 30,
                width: 400,
                height: 240,
            })
        );

        let renamed_references = BTreeMap::from([(
            "block-canonical".to_owned(),
            CanvasFileReference {
                file: "Renamed.md".into(),
                subpath: Some("#^part".into()),
            },
        )]);
        let exported = export_obsidian_canvas(&layout, &renamed_references).unwrap();
        let value: serde_json::Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(value["nodes"][0]["text"], "**Alpha**");
        assert_eq!(value["nodes"][0]["customNode"]["keep"], true);
        assert_eq!(value["nodes"][1]["file"], "Renamed.md");
        assert_eq!(value["nodes"][1]["subpath"], "#^part");
        assert_eq!(value["nodes"][1]["x"], 20);
        assert!(value["nodes"][1].get("canonical_id").is_none());
        assert_eq!(value["nodes"][2]["url"], "https://example.test");
        assert_eq!(value["nodes"][3]["label"], "Group");
        assert_eq!(value["edges"][0]["fromNode"], "text-card");
        assert_eq!(value["edges"][0]["customEdge"], 7);
    }

    #[test]
    fn rejects_canvas_edges_that_reference_missing_nodes() {
        let source = r#"{"nodes":[],"edges":[{"id":"edge-one","fromNode":"missing","toNode":"also-missing"}]}"#;
        let error = import_obsidian_canvas(source, &BTreeMap::new()).unwrap_err();
        assert!(error.contains("edge-one"));
    }

    #[test]
    fn imports_bom_crlf_and_unicode_and_keeps_unresolved_file_cards() {
        let source = r##"{
          "nodes": [
            {"id":"text-card","type":"text","x":0,"y":1,"width":300,"height":200,"text":"Καλημέρα 🌱"},
            {"id":"known-file","type":"file","x":20,"y":30,"width":400,"height":240,"file":"資料/é.md","subpath":"#見出し"},
            {"id":"unavailable-file","type":"file","x":50,"y":60,"width":200,"height":100,"file":"remote/entry.md"}
          ],
          "edges": [
            {"id":"edge-one","fromNode":"text-card","toNode":"known-file","label":"関係 🔗"}
          ]
        }"##;
        let source = format!("\u{feff}{}", source.replace('\n', "\r\n"));
        let references = BTreeMap::from([(
            CanvasFileReference {
                file: "資料/é.md".into(),
                subpath: Some("#見出し".into()),
            },
            "block-canonical".to_owned(),
        )]);

        let canvas = import_obsidian_canvas(&source, &references).unwrap();
        assert_eq!(canvas.nodes[0].text.as_deref(), Some("Καλημέρα 🌱"));
        assert_eq!(
            canvas.nodes[1].canonical_id.as_deref(),
            Some("block-canonical")
        );
        assert_eq!(canvas.nodes[2].canonical_id, None);
        assert_eq!(canvas.nodes[2].file.as_deref(), Some("remote/entry.md"));
        assert_eq!(canvas.edges[0].label.as_deref(), Some("関係 🔗"));

        let file_references = BTreeMap::from([(
            "block-canonical".to_owned(),
            CanvasFileReference {
                file: "移動後/é.md".into(),
                subpath: Some("#見出し".into()),
            },
        )]);
        let exported = export_obsidian_canvas(&canvas, &file_references).unwrap();
        let value: Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(value["nodes"][0]["text"], "Καλημέρα 🌱");
        assert_eq!(value["nodes"][1]["file"], "移動後/é.md");
        assert_eq!(value["nodes"][2]["file"], "remote/entry.md");
        assert_eq!(value["edges"][0]["label"], "関係 🔗");
    }

    #[test]
    fn accepts_an_empty_canvas_document_but_rejects_empty_input() {
        assert!(import_obsidian_canvas("", &BTreeMap::new()).is_err());
        let canvas = import_obsidian_canvas("{}", &BTreeMap::new()).unwrap();
        assert!(canvas.is_empty());
        assert_eq!(
            export_obsidian_canvas(&canvas, &BTreeMap::new()).unwrap(),
            "{}"
        );
    }

    #[test]
    fn moving_cards_changes_only_their_coordinates() {
        let mut document = serde_json::json!({
            "id": "spatial",
            "kind": "graph",
            "custom": { "kept": true },
            "nodes": [
                { "id": "text", "type": "text", "text": "Alpha", "x": 0, "y": 0, "width": 10, "height": 10 },
                { "id": "note", "type": "file", "file": "Alpha.md", "canonical_id": "note-alpha",
                  "x": 5, "y": 5, "width": 20, "height": 30 },
                { "id": "twin-a", "type": "file", "file": "Bravo.md", "canonical_id": "note-bravo",
                  "x": 1, "y": 1, "width": 10, "height": 10 },
                { "id": "twin-b", "type": "file", "file": "Bravo.md", "canonical_id": "note-bravo",
                  "x": 2, "y": 2, "width": 10, "height": 10 }
            ],
            "positions": { "note-alpha": { "x": 7, "y": 7, "width": 40, "height": 50 } }
        });
        let moves = [
            CanvasCardMove {
                node_id: "text".into(),
                x: -100,
                y: 200,
            },
            CanvasCardMove {
                node_id: "note".into(),
                x: 300,
                y: -4,
            },
            CanvasCardMove {
                node_id: "twin-b".into(),
                x: 9,
                y: 9,
            },
        ];
        move_canvas_cards(&mut document, &moves).unwrap();

        assert_eq!(document["nodes"][0]["x"], -100);
        assert_eq!(document["nodes"][0]["y"], 200);
        // A unique canonical card moves in `positions` and keeps the size stored there.
        assert_eq!(
            document["positions"]["note-alpha"],
            serde_json::json!({ "x": 300, "y": -4, "width": 40, "height": 50 })
        );
        assert_eq!(document["nodes"][1]["x"], 5);
        // Two cards share an ID, so each keeps its own coordinates.
        assert_eq!(document["nodes"][3]["x"], 9);
        assert!(document["positions"].get("note-bravo").is_none());
        assert_eq!(document["custom"]["kept"], true);
        let canvas: GraphCanvas = serde_json::from_value(document).unwrap();
        canvas.validate().unwrap();
    }

    #[test]
    fn a_canonical_card_without_a_position_gets_one_with_its_own_size() {
        let mut document = serde_json::json!({
            "nodes": [{ "id": "note", "type": "file", "file": "Alpha.md", "canonical_id": "note-alpha",
                        "x": 5, "y": 5, "width": 20, "height": 30 }]
        });
        move_canvas_cards(
            &mut document,
            &[CanvasCardMove {
                node_id: "note".into(),
                x: 1,
                y: 2,
            }],
        )
        .unwrap();
        assert_eq!(
            document["positions"]["note-alpha"],
            serde_json::json!({ "x": 1, "y": 2, "width": 20, "height": 30 })
        );
    }

    #[test]
    fn moving_a_missing_or_repeated_card_changes_nothing() {
        let original = serde_json::json!({
            "nodes": [{ "id": "text", "type": "text", "text": "Alpha", "x": 0, "y": 0, "width": 10, "height": 10 }]
        });
        let mut document = original.clone();
        let missing = [CanvasCardMove {
            node_id: "gone".into(),
            x: 1,
            y: 1,
        }];
        assert!(move_canvas_cards(&mut document, &missing).is_err());
        assert_eq!(document, original);
        let repeated = [
            CanvasCardMove {
                node_id: "text".into(),
                x: 1,
                y: 1,
            },
            CanvasCardMove {
                node_id: "text".into(),
                x: 2,
                y: 2,
            },
        ];
        let mut document = original.clone();
        assert!(move_canvas_cards(&mut document, &repeated).is_err());
        assert_eq!(document, original);
    }

    #[test]
    fn adding_and_removing_cards_keeps_the_canvas_valid() {
        let mut document = serde_json::json!({
            "nodes": [
                { "id": "a", "type": "text", "text": "Alpha", "x": 0, "y": 0, "width": 10, "height": 10 },
                { "id": "b", "type": "file", "file": "Bravo.md", "canonical_id": "note-bravo",
                  "x": 20, "y": 0, "width": 10, "height": 10 }
            ],
            "edges": [{ "id": "e", "fromNode": "a", "toNode": "b" }],
            "positions": { "note-bravo": { "x": 30, "y": 5, "width": 10, "height": 10 } }
        });
        let card = CanvasNode {
            id: "c".into(),
            kind: CanvasNodeKind::Text,
            x: 1,
            y: 2,
            width: 260,
            height: 120,
            color: None,
            file: None,
            subpath: None,
            text: Some("Item".into()),
            url: None,
            label: None,
            background: None,
            background_style: None,
            canonical_id: None,
            extra: BTreeMap::new(),
        };
        add_canvas_card(&mut document, &card).unwrap();
        assert!(
            add_canvas_card(&mut document, &card).is_err(),
            "IDs stay unique"
        );
        remove_canvas_card(&mut document, "b").unwrap();

        let canvas: GraphCanvas = serde_json::from_value(document.clone()).unwrap();
        canvas.validate().unwrap();
        assert_eq!(
            canvas
                .nodes
                .iter()
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert!(
            canvas.edges.is_empty(),
            "the edge to the removed card goes too"
        );
        assert!(canvas.positions.is_empty());
        assert!(remove_canvas_card(&mut document, "b").is_err());
    }

    #[test]
    fn a_position_stays_while_another_card_shows_the_same_note() {
        let mut document = serde_json::json!({
            "nodes": [
                { "id": "a", "type": "file", "file": "Bravo.md", "canonical_id": "note-bravo",
                  "x": 0, "y": 0, "width": 10, "height": 10 },
                { "id": "b", "type": "file", "file": "Bravo.md", "canonical_id": "note-bravo",
                  "x": 20, "y": 0, "width": 10, "height": 10 }
            ],
            "positions": { "note-bravo": { "x": 30, "y": 5, "width": 10, "height": 10 } }
        });
        remove_canvas_card(&mut document, "a").unwrap();
        assert!(document["positions"].get("note-bravo").is_some());
    }
}
