//! Fenced `view` blocks (REQ-VUE-11). A note may hold a fenced code block whose info string
//! is `view` and whose body is a saved view's ID or an inline view spec. The app draws it
//! wherever it draws the note's content, and the Markdown is never changed. The core reads
//! the body itself, from an open session's live document (REQ-EDT-10) or from the saved file, so
//! the renderer names a block only by its position and never sends a spec or formula text
//! for execution (INV-CORE-01).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::views::{
    IntrinsicFileField, SavedViewField, SavedViewKind, SavedViewResult, SavedViewSort,
    SavedViewSortDirection, SavedViewSpec, safe_view_id,
};

/// The info word that marks a fenced block as a view.
pub const VIEW_FENCE_INFO: &str = "view";
/// The internal ID an inline spec runs under. Nothing can refer to an inline spec (D99).
pub const INLINE_VIEW_ID: &str = "view-block";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ViewBlockSeverity {
    Info,
    Warning,
}

/// A note about one view block. It is shown on the block, never in the Markdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ViewBlockDiagnostic {
    pub severity: ViewBlockSeverity,
    pub code: String,
    pub message: String,
}

impl ViewBlockDiagnostic {
    fn warning(code: &str, message: impl Into<String>) -> Self {
        Self {
            severity: ViewBlockSeverity::Warning,
            code: code.into(),
            message: message.into(),
        }
    }
}

/// What a view block's body names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewBlockBody {
    /// A saved view in `.notes-app/views/`, by ID.
    Saved(String),
    /// An inline spec, completed with the in-memory defaults and run as an in-memory view.
    Inline {
        spec: Box<SavedViewSpec>,
        caption: Option<String>,
        diagnostics: Vec<ViewBlockDiagnostic>,
    },
}

/// A block body resolved to the spec it draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedViewBlock {
    pub view: SavedViewSpec,
    /// True for an inline spec; false for a saved view named by ID.
    pub inline: bool,
    pub caption: Option<String>,
    pub diagnostics: Vec<ViewBlockDiagnostic>,
}

/// The sort an inline spec takes when it names none: name, then path (D96, D99).
pub fn default_view_sort() -> Vec<SavedViewSort> {
    [IntrinsicFileField::Name, IntrinsicFileField::Path]
        .into_iter()
        .map(|file| SavedViewSort {
            field: SavedViewField::File { file },
            dir: SavedViewSortDirection::Asc,
        })
        .collect()
}

/// What an inline spec may say. Anything else is most likely a misspelled member.
const BLOCK_KEYS: [&str; 16] = [
    "name",
    "kind",
    "source",
    "fields",
    "sort",
    "group_by",
    "column_field",
    "tree",
    "edge_predicates",
    "rules",
    "on_drop",
    "on_connect",
    "lens",
    "nodes",
    "edges",
    "positions",
];

/// Reads a block body: a saved view's ID alone on one line, or a JSON object that needs
/// only `kind` and `source` (D99). An `id` in an inline spec is ignored with an info
/// diagnostic, and `name` becomes the caption. A kind option with no sensible default
/// (a board's column field, a graph's edge predicates, or a tree's predicate) is required.
/// Tree direction and depth use D125 defaults.
pub fn parse_view_block(body: &str) -> Result<ViewBlockBody, ViewBlockDiagnostic> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(ViewBlockDiagnostic::warning(
            "view_block_empty",
            "This view block is empty. Write a saved view's ID or a view spec.",
        ));
    }
    if !trimmed.starts_with('{') {
        if !trimmed.contains('\n') && safe_view_id(trimmed) {
            return Ok(ViewBlockBody::Saved(trimmed.to_string()));
        }
        return Err(ViewBlockDiagnostic::warning(
            "view_block_unreadable",
            "A view block holds a saved view's ID alone on one line, or a JSON view spec.",
        ));
    }

    let invalid = |detail: String| {
        ViewBlockDiagnostic::warning(
            "view_block_invalid",
            format!("The view spec in this block is invalid: {detail}"),
        )
    };
    let mut object = match serde_json::from_str::<Value>(trimmed) {
        Ok(Value::Object(object)) => object,
        Ok(_) => return Err(invalid("it must be a JSON object".into())),
        Err(error) => return Err(invalid(error.to_string())),
    };
    let mut diagnostics = Vec::new();
    if object.remove("id").is_some() {
        diagnostics.push(ViewBlockDiagnostic {
            severity: ViewBlockSeverity::Info,
            code: "view_block_inline_id_ignored".into(),
            message: "An inline view has no ID, so this one is ignored. To draw a saved view, put its ID alone in the block.".into(),
        });
    }
    let unknown = object
        .keys()
        .filter(|key| !BLOCK_KEYS.contains(&key.as_str()))
        .map(|key| format!("`{key}`"))
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        diagnostics.push(ViewBlockDiagnostic {
            severity: ViewBlockSeverity::Info,
            code: "view_block_unknown_member".into(),
            message: format!("Ignored, because a view has no {}.", unknown.join(", ")),
        });
    }
    let caption = match object.remove("name") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if !name.trim().is_empty() => Some(name),
        Some(Value::String(_)) => None,
        Some(_) => return Err(invalid("name must be text".into())),
    };
    for member in ["kind", "source"] {
        if !object.contains_key(member) {
            return Err(ViewBlockDiagnostic::warning(
                "view_block_member_missing",
                format!("This view block needs `{member}`."),
            ));
        }
    }
    object.insert("id".into(), Value::String(INLINE_VIEW_ID.into()));
    object.insert(
        "name".into(),
        Value::String(caption.clone().unwrap_or_else(|| "View".into())),
    );
    let mut spec: SavedViewSpec = serde_json::from_value(Value::Object(object))
        .map_err(|error| invalid(error.to_string()))?;
    let missing = match spec.kind {
        SavedViewKind::Board if spec.column_field.is_none() && spec.group_by.is_none() => {
            Some("column_field")
        }
        SavedViewKind::Graph if spec.edge_predicates.is_empty() => Some("edge_predicates"),
        SavedViewKind::Tree if spec.tree.is_none() => Some("tree"),
        _ => None,
    };
    if let Some(member) = missing {
        return Err(ViewBlockDiagnostic::warning(
            "view_block_member_missing",
            format!(
                "This {} view block needs `{member}`.",
                serde_json::to_value(spec.kind)
                    .ok()
                    .and_then(|kind| kind.as_str().map(str::to_owned))
                    .unwrap_or_default()
            ),
        ));
    }
    if spec.sort.is_empty() {
        spec.sort = default_view_sort();
    }
    spec.validate().map_err(invalid)?;
    Ok(ViewBlockBody::Inline {
        spec: Box::new(spec),
        caption,
        diagnostics,
    })
}

/// IDs to try, in order, for a new saved view: its name as a file name, or `fallback` when
/// nothing of the name is left, then numbered copies. Nothing is overwritten; the writer
/// refuses an existing file.
pub fn generated_view_ids(
    name: Option<&str>,
    fallback: &str,
) -> impl Iterator<Item = String> + use<> {
    let mut base = String::new();
    for character in name.unwrap_or_default().chars() {
        if character.is_ascii_alphanumeric() {
            base.push(character.to_ascii_lowercase());
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-');
        }
    }
    let mut base = base.trim_end_matches('-').to_string();
    base.truncate(64);
    if base.is_empty() {
        base = fallback.into();
    }
    std::iter::once(base.clone()).chain((2..=99).map(move |n| format!("{base}-{n}")))
}

/// Which block to run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ViewBlockTarget {
    /// In an open editor session: a view fence in the named live revision, by the ordinal
    /// assigned to it by the core parse of the whole note.
    Live {
        note_id: String,
        rev: u32,
        block_ordinal: u32,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum ViewBlockError {
    #[error("view block revision conflict (requested {requested}, current {current})")]
    RevisionConflict { requested: u32, current: u32 },
    #[error(transparent)]
    Core(#[from] crate::Error),
}

impl ViewBlockError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::RevisionConflict { .. } => "revision_conflict",
            Self::Core(error) => error.code(),
        }
    }
}

pub type ViewBlockRunOutcome = std::result::Result<ViewBlockResult, ViewBlockError>;
pub type ViewBlockSaveOutcome =
    std::result::Result<crate::views::SavedViewDocument, ViewBlockError>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ViewBlockRequest {
    /// The note that holds the block. `"focus"` and a tree's root resolve to it (D99).
    pub path: String,
    pub target: ViewBlockTarget,
    /// A sort chosen in the widget for this session. It is never written (D99).
    #[serde(default)]
    pub sort: Option<Vec<SavedViewSort>>,
    pub cursor: Option<String>,
    pub page_size: u32,
    pub today: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ViewBlockSaveRequest {
    pub path: String,
    pub target: ViewBlockTarget,
    /// The widget's session sort, written as the saved view's sort when present.
    #[serde(default)]
    pub sort: Option<Vec<SavedViewSort>>,
    /// What the person called the view; the block's own `name` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    pub today: String,
}

/// A view block's rows, or why there are none. `body` is the fence body the core read
/// (LF line breaks), so the caller can confirm it is drawing the block it asked about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ViewBlockResult {
    Ready {
        body: String,
        /// The inline spec's `name`, or the saved view's name.
        caption: Option<String>,
        /// True for an inline spec, which Save as view can write to a file.
        inline: bool,
        view: Box<SavedViewSpec>,
        result: Box<SavedViewResult>,
        diagnostics: Vec<ViewBlockDiagnostic>,
    },
    Problem {
        body: Option<String>,
        diagnostic: ViewBlockDiagnostic,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inline(body: &str) -> (SavedViewSpec, Option<String>, Vec<ViewBlockDiagnostic>) {
        match parse_view_block(body).unwrap() {
            ViewBlockBody::Inline {
                spec,
                caption,
                diagnostics,
            } => (*spec, caption, diagnostics),
            ViewBlockBody::Saved(id) => panic!("expected an inline spec, got {id}"),
        }
    }

    fn refusal(body: &str) -> String {
        parse_view_block(body).unwrap_err().message
    }

    #[test]
    fn the_blocks_the_insert_dialog_writes_are_read() {
        for body in [
            r#"{"kind":"table","source":{"folder":"Group"},"fields":[{"file":"name"},"status"]}"#,
            r#"{"kind":"list","source":"notes"}"#,
            r#"{"kind":"board","source":"notes","column_field":"status"}"#,
            r#"{"kind":"tree","source":"notes","tree":{"predicate":"part_of"}}"#,
            r#"{"kind":"graph","source":"notes","edge_predicates":["part_of"]}"#,
        ] {
            assert!(parse_view_block(body).is_ok(), "{body}");
        }
    }

    #[test]
    fn live_view_block_requests_carry_the_core_note_revision_and_ordinal() {
        let input = serde_json::json!({
            "path": "item.md",
            "target": { "kind": "live", "note_id": "item-session", "rev": 7, "block_ordinal": 1 },
            "sort": null,
            "cursor": null,
            "page_size": 50,
            "today": "2026-12-13"
        });
        let request: ViewBlockRequest = serde_json::from_value(input.clone()).unwrap();
        assert!(matches!(
            request.target,
            ViewBlockTarget::Live {
                note_id,
                rev: 7,
                block_ordinal: 1
            } if note_id == "item-session"
        ));
        assert!(input.get("formula").is_none());
    }

    #[test]
    fn saved_line_view_block_targets_are_rejected() {
        let target = serde_json::from_value::<ViewBlockTarget>(serde_json::json!({
            "kind": "saved",
            "line": 3
        }));
        assert!(
            target.is_err(),
            "a renderer must not address a view block by line"
        );
    }

    #[test]
    fn a_saved_view_id_stands_alone_on_one_line() {
        assert_eq!(
            parse_view_block("  item-table \n"),
            Ok(ViewBlockBody::Saved("item-table".into()))
        );
        for body in ["", "two\nlines", "../escape", "{not json", "[1]"] {
            assert!(parse_view_block(body).is_err(), "{body:?} must be refused");
        }
    }

    #[test]
    fn an_inline_spec_needs_only_kind_and_source_and_takes_in_memory_defaults() {
        let (spec, caption, diagnostics) =
            inline(r#"{"kind":"table","source":{"folder":"Alpha"}}"#);
        assert_eq!(spec.id, INLINE_VIEW_ID);
        assert!(spec.fields.is_empty(), "empty fields take the D96 defaults");
        assert_eq!(spec.sort, default_view_sort());
        assert_eq!((caption, diagnostics.len()), (None, 0));

        let (spec, caption, diagnostics) = inline(
            r#"{"id":"elsewhere","name":"Entries","kind":"list","source":"focus","sort":[{"field":"status","dir":"desc"}]}"#,
        );
        assert_eq!(caption.as_deref(), Some("Entries"));
        assert_eq!(
            (spec.id.as_str(), spec.name.as_str()),
            (INLINE_VIEW_ID, "Entries")
        );
        assert_eq!(spec.sort.len(), 1);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, ViewBlockSeverity::Info);
        assert_eq!(diagnostics[0].code, "view_block_inline_id_ignored");
    }

    #[test]
    fn a_misspelled_member_is_named() {
        let parsed = parse_view_block(r#"{"kind":"table","source":"notes","columns":["a"]}"#);
        let Ok(ViewBlockBody::Inline { diagnostics, .. }) = parsed else {
            panic!("{parsed:?}");
        };
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "view_block_unknown_member");
        assert!(diagnostics[0].message.contains("`columns`"));
    }

    #[test]
    fn missing_members_and_kind_options_are_named() {
        assert!(refusal(r#"{"source":"focus"}"#).contains("`kind`"));
        assert!(refusal(r#"{"kind":"list"}"#).contains("`source`"));
        assert!(refusal(r#"{"kind":"board","source":"notes"}"#).contains("`column_field`"));
        assert!(refusal(r#"{"kind":"graph","source":"notes"}"#).contains("`edge_predicates`"));
        assert!(refusal(r#"{"kind":"tree","source":"focus"}"#).contains("`tree`"));
        assert!(refusal(r#"{"kind":"list","source":"elsewhere"}"#).contains("invalid"));
        assert!(refusal(r#"{"kind":"list","source":"notes","name":3}"#).contains("name"));
        let (spec, ..) = inline(r#"{"kind":"board","source":"notes","column_field":"status"}"#);
        assert_eq!(spec.column_field.as_deref(), Some("status"));
    }

    #[test]
    fn generated_ids_are_safe_file_names_from_the_caption() {
        let ids = generated_view_ids(Some("Open entries / Alpha"), "view")
            .take(3)
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            [
                "open-entries-alpha",
                "open-entries-alpha-2",
                "open-entries-alpha-3"
            ]
        );
        assert_eq!(generated_view_ids(None, "view").next().unwrap(), "view");
        assert_eq!(
            generated_view_ids(Some("··"), "view").next().unwrap(),
            "view"
        );
        assert!(generated_view_ids(Some(&"x".repeat(200)), "view").all(|id| safe_view_id(&id)));
    }
}
