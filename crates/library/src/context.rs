//! Features layer: the context a note gives for suggestions (spec section 7, step 1).
//!
//! Built from the note's text with the core's Comrak analysis, so headings and links are
//! the ones the index sees. Only the interop keys `aliases` and `tags` are read from
//! front matter (INV-OPEN-01).

use notes_core::index::{frontmatter_aliases, frontmatter_tags};
use notes_core::markdown::link_name;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::normalize::fold;
use crate::paths;

/// The most characters of focused text a context carries.
pub const MAX_CONTEXT_CHARS: usize = 4_000;
const MAX_LINKED: usize = 20;

/// What the suggestions follow (E8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ContextMode {
    /// The section under the cursor's heading.
    #[default]
    FollowCursor,
    WholeNote,
    Selection,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct SuggestContext {
    /// The note's file name without its extension.
    pub title: String,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
    /// Outermost heading first; the last is the one the cursor is under.
    pub heading_path: Vec<String>,
    /// The section, whole note, or selection, as text, capped.
    pub focus_text: String,
    /// Names of the notes this note links to (one hop).
    pub linked: Vec<String>,
}

fn cap(text: &str) -> String {
    text.chars().take(MAX_CONTEXT_CHARS).collect()
}

/// Front matter at the very start of the text, as a byte length to skip.
fn front_matter_end(text: &str) -> usize {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let offset = text.len() - body.len();
    let Some(rest) = body
        .strip_prefix("---\n")
        .or_else(|| body.strip_prefix("---\r\n"))
    else {
        return 0;
    };
    let start = body.len() - rest.len();
    let mut position = 0;
    for line in rest.split_inclusive('\n') {
        position += line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return offset + start + position;
        }
    }
    0
}

/// Builds the context for one note. `cursor_line` is 1-based.
pub fn note_context(
    path: &str,
    text: &str,
    mode: ContextMode,
    cursor_line: Option<u32>,
    selection: Option<&str>,
) -> SuggestContext {
    let analysis = notes_core::analyze(text);
    let front = analysis
        .frontmatter
        .as_ref()
        .and_then(|front| front.value.as_ref());
    let mut tags = frontmatter_tags(front);
    tags.extend(analysis.tags.iter().map(|tag| tag.name.clone()));
    let mut seen = std::collections::HashSet::new();
    tags.retain(|tag| seen.insert(fold(tag)));

    let mut linked = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for link in &analysis.links {
        let name = if link.wiki {
            link.target
                .split(['#', '|'])
                .next()
                .unwrap_or_default()
                .trim()
        } else if paths::has_scheme(&link.target) {
            continue;
        } else {
            link.target
                .split(['#', '?'])
                .next()
                .unwrap_or_default()
                .trim()
        };
        let name = paths::stem(&link_name(name, link.kind)).to_string();
        if !name.is_empty() && seen.insert(fold(&name)) {
            linked.push(name);
        }
        if linked.len() >= MAX_LINKED {
            break;
        }
    }

    let headings: Vec<&notes_core::Block> = analysis
        .blocks
        .iter()
        .filter(|block| block.kind == "heading")
        .collect();
    let mut heading_path = Vec::new();
    let focus_text = match mode {
        ContextMode::Selection => cap(selection.unwrap_or_default()),
        ContextMode::WholeNote => cap(&analysis.text),
        ContextMode::FollowCursor => {
            let line = cursor_line.unwrap_or(1);
            let current = headings
                .iter()
                .rposition(|heading| heading.line_start <= line);
            match current {
                Some(position) => {
                    let heading = headings[position];
                    heading_path = heading.enclosing_headings.iter().cloned().collect();
                    let depth = heading.enclosing_headings.len();
                    let end = headings[position + 1..]
                        .iter()
                        .find(|next| next.enclosing_headings.len() <= depth)
                        .map(|next| next.byte_start as usize)
                        .unwrap_or(text.len());
                    let start = heading.byte_start as usize;
                    cap(text.get(start..end).unwrap_or_default())
                }
                None => {
                    let start = front_matter_end(text);
                    let end = headings
                        .first()
                        .map(|heading| heading.byte_start as usize)
                        .unwrap_or(text.len());
                    cap(text.get(start..end.max(start)).unwrap_or_default())
                }
            }
        }
    };
    // Heading lines in the focused Markdown keep their `#`; drop it for matching.
    let focus_text = focus_text
        .lines()
        .map(|line| line.trim_start_matches('#').trim_start())
        .collect::<Vec<_>>()
        .join("\n");

    SuggestContext {
        title: paths::stem(path).to_string(),
        aliases: frontmatter_aliases(front),
        tags,
        heading_path,
        focus_text,
        linked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "---\naliases: [First entry]\ntags: [group]\n---\nIntro about [[Beta]].\n\n# Part one\n\nText on alpha.\n\n## Detail\n\nDeep text on gamma.\n\n# Part two\n\nOther text #topic.\n";

    #[test]
    fn follows_the_section_under_the_cursor() {
        let context = note_context(
            "notes/Alpha.md",
            NOTE,
            ContextMode::FollowCursor,
            Some(13),
            None,
        );
        assert_eq!(context.title, "Alpha");
        assert_eq!(context.aliases, ["First entry"]);
        assert_eq!(context.tags, ["group", "topic"]);
        assert_eq!(context.linked, ["Beta"]);
        assert_eq!(context.heading_path, ["Part one", "Detail"]);
        assert!(context.focus_text.contains("Deep text on gamma"));
        assert!(!context.focus_text.contains("Other text"));
    }

    #[test]
    fn tags_and_aliases_are_read_as_the_index_reads_them() {
        let context = |front: &str| {
            let note = format!("---\n{front}\n---\n");
            note_context("Alpha.md", &note, ContextMode::WholeNote, None, None)
        };
        assert_eq!(context("aliases: Entry, First").aliases, ["Entry, First"]);
        assert_eq!(context("aliases: 2024").aliases, ["2024"]);
        assert_eq!(context("tags: item topic").tags, ["item", "topic"]);
        assert_eq!(context("Tags: [item]").tags, ["item"]);
    }

    #[test]
    fn a_linked_name_is_read_without_its_url_escapes() {
        let note = "[x](Group/Entr%C3%A9e%20one.md) and [[Beta]]\n";
        let context = note_context("Alpha.md", note, ContextMode::WholeNote, None, None);
        assert_eq!(context.linked, ["Entrée one", "Beta"]);
    }

    #[test]
    fn a_heading_section_includes_its_subsections() {
        let context = note_context("Alpha.md", NOTE, ContextMode::FollowCursor, Some(9), None);
        assert_eq!(context.heading_path, ["Part one"]);
        assert!(context.focus_text.contains("Text on alpha"));
        assert!(context.focus_text.contains("Deep text on gamma"));
        assert!(!context.focus_text.contains("Other text"));
    }

    #[test]
    fn before_the_first_heading_the_intro_is_the_focus() {
        let context = note_context("Alpha.md", NOTE, ContextMode::FollowCursor, Some(2), None);
        assert!(context.heading_path.is_empty());
        assert!(context.focus_text.starts_with("Intro about"));
        assert!(!context.focus_text.contains("aliases"));
    }

    #[test]
    fn whole_note_and_selection_modes() {
        let whole = note_context("Alpha.md", NOTE, ContextMode::WholeNote, None, None);
        assert!(whole.focus_text.contains("Other text"));
        let selection = note_context(
            "Alpha.md",
            NOTE,
            ContextMode::Selection,
            None,
            Some("only this"),
        );
        assert_eq!(selection.focus_text, "only this");
    }

    #[test]
    fn focused_text_is_capped() {
        let long = "word ".repeat(5_000);
        let context = note_context("Alpha.md", &long, ContextMode::WholeNote, None, None);
        assert!(context.focus_text.chars().count() <= MAX_CONTEXT_CHARS);
    }
}
