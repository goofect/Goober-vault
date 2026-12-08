//! The core's Comrak parse for synchronous editor slice validation (D16). Keep options
//! aligned with `crates/core/src/markdown.rs::options` (parse-relevant fields only).

use wasm_bindgen::prelude::*;

fn options() -> comrak::Options<'static> {
    let mut o = comrak::Options::default();
    let e = &mut o.extension;
    e.strikethrough = true;
    e.table = true;
    e.autolink = true;
    e.tasklist = true;
    o.parse.relaxed_tasklist_matching = true;
    e.footnotes = true;
    e.front_matter_delimiter = Some("---".to_string());
    e.ofm_callouts = true;
    e.ofm_comments = true;
    e.ofm_block_ids = true;
    e.math_dollars = true;
    e.highlight = true;
    e.wikilinks_title_after_pipe = true;
    o
}

/// Top-level blocks in `text`. A slice edit is accepted only when this stays 1.
#[wasm_bindgen]
pub fn top_level_blocks(text: &str) -> usize {
    let arena = comrak::Arena::new();
    let options = options();
    let root = comrak::parse_document(&arena, text, &options);
    root.children().count()
}

/// Whether `text` is still exactly one block (the slice-split check).
#[wasm_bindgen]
pub fn is_single_block(text: &str) -> bool {
    top_level_blocks(text) == 1
}

#[cfg(test)]
mod tests {
    use super::{is_single_block, top_level_blocks};

    #[test]
    fn keeps_a_single_paragraph_but_rejects_a_second_block() {
        assert!(is_single_block("A paragraph with **formatting**."));
        assert_eq!(top_level_blocks("A paragraph.\n\nA second paragraph."), 2);
        assert!(!is_single_block("A paragraph.\n\nA second paragraph."));
    }

    #[test]
    fn a_list_remains_one_structural_block() {
        assert!(is_single_block("- first\n- second"));
        assert!(is_single_block("- first\n  lazy continuation\n- second"));
        assert!(is_single_block("- outer\n  - nested"));
        assert!(is_single_block("| head |\n| --- |\n| cell |"));
        assert!(is_single_block("~~~text\ncode\n~~~"));
    }
}
