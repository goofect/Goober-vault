//! Ranking measurements over labeled notes: precision and recall at 5 (W8 L0).

use notes_library::{ContextMode, Library, SuggestRequest, note_context};

use super::synthetic::LabeledNote;

pub const AT: usize = 5;

#[derive(Debug, Default, Clone, Copy)]
pub struct Quality {
    /// Relevant articles among the first five suggestions, over five.
    pub precision: f64,
    /// Relevant articles among the first five, over the relevant articles.
    pub recall: f64,
}

/// The top suggestions' article ids for one note, whole-note context, one work.
pub fn top(library: &Library, note: &LabeledNote, limit: usize) -> Vec<String> {
    let context = note_context(&note.path, &note.text, ContextMode::WholeNote, None, None);
    library
        .suggest(&SuggestRequest {
            revision: 0,
            vault_key: None,
            note_key: Some(note.path.clone()),
            context,
            limit: Some(limit as u32),
        })
        .unwrap()
        .groups
        .into_iter()
        .filter_map(|group| group.variants.into_iter().next())
        .map(|hit| hit.article_id)
        .collect()
}

pub fn quality(library: &Library, notes: &[LabeledNote]) -> Quality {
    let mut total = Quality::default();
    for note in notes {
        let found = top(library, note, AT);
        let hits = found
            .iter()
            .take(AT)
            .filter(|id| note.relevant.contains(id))
            .count() as f64;
        total.precision += hits / AT as f64;
        total.recall += hits / note.relevant.len().min(AT) as f64;
    }
    let count = notes.len().max(1) as f64;
    Quality {
        precision: total.precision / count,
        recall: total.recall / count,
    }
}
