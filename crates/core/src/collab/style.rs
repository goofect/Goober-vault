//! How the shared text becomes Markdown bytes. The Yrs text holds the editor's
//! LF-normalized text, so every peer renders the same bytes from the same text only when
//! the note's byte layout is a pure function of that text: one line terminator used
//! throughout (or none) and a BOM or not. A note with mixed terminators cannot be
//! rendered without normalizing it (D41), so it is not co-edited.

use serde::{Deserialize, Serialize};

use crate::source_offset::{LineTerminator, SourceOffsetMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Eol {
    Lf,
    Crlf,
    Cr,
}

impl Eol {
    fn text(self) -> &'static str {
        match self {
            Eol::Lf => "\n",
            Eol::Crlf => "\r\n",
            Eol::Cr => "\r",
        }
    }
}

/// The byte layout every peer renders the shared text with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextStyle {
    pub bom: bool,
    pub eol: Eol,
}

impl TextStyle {
    /// The style of `source`, or `None` when it mixes line terminators (or is not text
    /// the offset map accepts).
    pub fn of(source: &str) -> Option<TextStyle> {
        let map = SourceOffsetMap::new(source.as_bytes()).ok()?;
        let mut terminators = map.line_terminators().iter().copied();
        let eol = match terminators.next() {
            None => Eol::Lf,
            Some(first) => {
                if terminators.any(|other| other != first) {
                    return None;
                }
                match first {
                    LineTerminator::Lf => Eol::Lf,
                    LineTerminator::CrLf => Eol::Crlf,
                    LineTerminator::Cr => Eol::Cr,
                }
            }
        };
        Some(TextStyle {
            bom: map.has_bom(),
            eol,
        })
    }

    /// The exact bytes of the note for this editor text.
    pub fn render(&self, editor_text: &str) -> String {
        let mut out = String::with_capacity(editor_text.len() + 3);
        if self.bom {
            out.push('\u{feff}');
        }
        if self.eol == Eol::Lf {
            out.push_str(editor_text);
        } else {
            out.push_str(&editor_text.replace('\n', self.eol.text()));
        }
        out
    }
}
