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

/// Whether `text` is still exactly one block (the slice-split check, 7.3). For a list
/// item or task slice, a second item beside it is a split too.
#[wasm_bindgen]
pub fn is_single_block(text: &str, list_item: bool) -> bool {
    let arena = comrak::Arena::new();
    let options = options();
    let root = comrak::parse_document(&arena, text, &options);
    let mut blocks = root.children();
    let (Some(block), None) = (blocks.next(), blocks.next()) else {
        return false;
    };
    let list = matches!(block.data.borrow().value, comrak::nodes::NodeValue::List(_));
    !(list_item && list && block.children().count() > 1)
}

#[cfg(test)]
mod tests {
    use super::{is_single_block, top_level_blocks};

    #[test]
    fn keeps_a_single_paragraph_but_rejects_a_second_block() {
        assert!(is_single_block("A paragraph with **formatting**.", false));
        assert_eq!(top_level_blocks("A paragraph.\n\nA second paragraph."), 2);
        assert!(!is_single_block(
            "A paragraph.\n\nA second paragraph.",
            false
        ));
    }

    #[test]
    fn a_list_remains_one_structural_block() {
        assert!(is_single_block("- first\n- second", false));
        assert!(is_single_block(
            "- first\n  lazy continuation\n- second",
            false
        ));
        assert!(is_single_block("- outer\n  - nested", false));
        assert!(is_single_block("| head |\n| --- |\n| cell |", false));
        assert!(is_single_block("~~~text\ncode\n~~~", false));
    }

    #[test]
    fn a_list_item_slice_cannot_gain_a_sibling() {
        assert!(!is_single_block("- first ^a\n- second", true));
        assert!(!is_single_block("- [ ] task\n- [ ] ", true));
        assert!(!is_single_block("1. first\n2. second", true));
        assert!(is_single_block("- first\n  lazy continuation", true));
        assert!(is_single_block("- outer\n  - nested\n  - other", true));
    }
}
