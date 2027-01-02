//! What the small pieces of a layout can be drawn as, and what they can tell (REQ-WRK-44 and
//! REQ-WRK-73).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutOrnament {
    Burst,
    Sparkle,
    Curl,
    Dots,
    Arch,
}

/// How a piece is drawn, where its kind has more than one way. Each kind takes its own of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutPieceForm {
    Filled,
    Toggle,
    Switch,
    Link,
    Bar,
    Field,
    Badge,
    Text,
    Number,
    Date,
    Select,
    Checkbox,
}

/// What a label can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutLabelValue {
    /// How many notes the folder has.
    Notes,
    /// How many problems it has.
    Problems,
    /// The name of the open note.
    Note,
    /// The folder the open note is in.
    Folder,
    /// One property of the open note.
    Property,
}

/// Whether a piece of this kind can be drawn so.
pub(super) fn has_form(kind: &str, form: LayoutPieceForm) -> bool {
    use LayoutPieceForm as Form;
    match kind {
        "buttons" => matches!(
            form,
            Form::Filled | Form::Toggle | Form::Switch | Form::Link | Form::Bar
        ),
        "search" => form == Form::Field,
        "label" => form == Form::Badge,
        "property" => matches!(
            form,
            Form::Text | Form::Number | Form::Date | Form::Select | Form::Checkbox
        ),
        _ => false,
    }
}
