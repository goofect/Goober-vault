//! A block move or extraction keeps the structure of every block it moves and of every
//! block it leaves behind, or is refused with both notes unchanged.

use std::fs;

use notes_core::index::BlockRef;
use notes_core::{
    BlockMoveDestination, BlockMovePosition, BlockMoveState, Error, Revision, SessionStorage,
    VaultSession,
};

struct Notes {
    vault: tempfile::TempDir,
    _data: tempfile::TempDir,
    session: VaultSession,
}

impl Notes {
    fn new(source: &str, destination: &str) -> Self {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        fs::write(vault.path().join("src.md"), source).unwrap();
        fs::write(vault.path().join("dst.md"), destination).unwrap();
        let storage = SessionStorage {
            data_dir: data.path().to_path_buf(),
            ..Default::default()
        };
        let session = VaultSession::open_with(vault.path(), &storage, |_| {}).unwrap();
        Self {
            vault,
            _data: data,
            session,
        }
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.vault.path().join(note)).unwrap()
    }

    fn revision(&self, note: &str) -> Revision {
        self.session.read_note_source(note).unwrap().revision
    }

    /// The innermost block that starts on the first line containing `text`.
    fn block(&self, note: &str, text: &str) -> BlockRef {
        let line = 1 + self
            .read(note)
            .split('\n')
            .position(|line| line.contains(text))
            .unwrap();
        let blocks = self.session.blocks(note).unwrap().blocks;
        let found = blocks
            .iter()
            .rfind(|block| block.line as usize == line)
            .unwrap();
        BlockRef {
            note: note.into(),
            block_id: found.block.block_id.clone(),
        }
    }

    fn try_move(&self, text: &str, position: BlockMovePosition) -> Result<String, Error> {
        let source = self.block("src.md", text);
        let plan = self.session.plan_block_move(
            &source,
            BlockMoveDestination {
                note: "dst.md".into(),
                position,
            },
            &self.revision("src.md"),
            &self.revision("dst.md"),
        )?;
        let report = self.session.commit_block_move(plan)?;
        assert_eq!(report.state, BlockMoveState::Completed, "{report:?}");
        Ok(report.anchor)
    }

    /// Returns the moved block's anchor.
    fn move_block(&self, text: &str) -> String {
        self.try_move(text, BlockMovePosition::EndOfNote).unwrap()
    }

    fn extract(&self, text: &str, title: &str) -> Result<(), Error> {
        let source = self.block("src.md", text);
        let plan =
            self.session
                .plan_block_extract(&source, None, title, &self.revision("src.md"), &[])?;
        let report = self.session.commit_block_extract(plan)?;
        assert_eq!(report.state, BlockMoveState::Completed, "{report:?}");
        Ok(())
    }
}

/// `source` with the block on the line containing `text` moved into `destination`.
#[track_caller]
fn assert_moves(
    source: &str,
    destination: &str,
    text: &str,
    source_after: &str,
    destination_after: &str,
) {
    let notes = Notes::new(source, destination);
    let anchor = notes.move_block(text);
    assert_eq!(notes.read("src.md"), source_after, "source");
    assert_eq!(
        notes.read("dst.md"),
        destination_after.replace("{a}", &anchor),
        "destination"
    );
    assert!(notes.session.incomplete_block_moves().unwrap().is_empty());
}

#[track_caller]
fn assert_refused(notes: &Notes, result: Result<impl std::fmt::Debug, Error>) {
    let error = result.expect_err("the move must be refused");
    assert!(matches!(error, Error::UnsafePatch(_)), "{error:?}");
    assert!(notes.session.incomplete_block_moves().unwrap().is_empty());
}

#[track_caller]
fn assert_move_refused(source: &str, destination: &str, text: &str) {
    let notes = Notes::new(source, destination);
    let result = notes.try_move(text, BlockMovePosition::EndOfNote);
    assert_refused(&notes, result);
    assert_eq!(notes.read("src.md"), source);
    assert_eq!(notes.read("dst.md"), destination);
}

// ------------------------------------------------------------- what stays behind

#[test]
fn moving_a_tab_nested_item_keeps_its_sibling() {
    assert_moves(
        "- parent\n\t- child\n\t- sibling\n",
        "Target\n",
        "- child",
        "- parent\n\t- sibling\n",
        "Target\n\n- child ^{a}\n",
    );
}

#[test]
fn moving_a_nested_task_keeps_its_sibling_task() {
    assert_moves(
        "- [ ] parent\n\t- [ ] child\n\t- [x] sibling\n- [ ] next\n",
        "Target\n",
        "child",
        "- [ ] parent\n\t- [x] sibling\n- [ ] next\n",
        "Target\n\n- [ ] child ^{a}\n",
    );
}

#[test]
fn moving_a_space_nested_item_keeps_its_sibling() {
    assert_moves(
        "- parent\n    - child\n    - sibling\n",
        "Target\n",
        "- child",
        "- parent\n    - sibling\n",
        "Target\n\n- child ^{a}\n",
    );
}

#[test]
fn moving_a_nested_item_keeps_crlf_bom_and_its_own_children() {
    assert_moves(
        "\u{feff}- parent\r\n\t- child\r\n\t\t- grand\r\n\t- sibling\r\n",
        "\u{feff}Target\r\n",
        "- child",
        "\u{feff}- parent\r\n\t- sibling\r\n",
        "\u{feff}Target\r\n\r\n- child ^{a}\r\n\t- grand\r\n",
    );
}

#[test]
fn moving_the_last_line_without_a_newline_leaves_its_neighbour_whole() {
    assert_moves(
        "- parent\n\t- sibling\n\t- child",
        "Target",
        "- child",
        "- parent\n\t- sibling\n",
        "Target\n\n- child ^{a}",
    );
}

#[test]
fn moving_a_nested_item_out_of_a_loose_list_leaves_one_blank_line() {
    assert_moves(
        "- parent\n\n  - child\n\n  - sibling\n",
        "Target\n",
        "- child",
        "- parent\n\n  - sibling\n",
        "Target\n\n- child ^{a}\n",
    );
}

#[test]
fn moving_an_item_nested_in_a_quote_keeps_the_quote() {
    assert_moves(
        "> - parent\n>   - child\n>   - sibling\n",
        "Target\n",
        "- child",
        "> - parent\n>   - sibling\n",
        "Target\n\n- child ^{a}\n",
    );
    assert_moves(
        "> - child\n>   - grand\n> - sibling\n",
        "Target\n",
        "- child",
        "> - sibling\n",
        "Target\n\n- child ^{a}\n  - grand\n",
    );
}

#[test]
fn moving_a_nested_ordered_item_keeps_the_others() {
    assert_moves(
        "1. parent\n   1. child\n   1. sibling\n2. next\n",
        "Target\n",
        "1. child",
        "1. parent\n   1. sibling\n2. next\n",
        "Target\n\n1. child ^{a}\n",
    );
}

#[test]
fn moving_an_indented_code_block_takes_its_indentation() {
    assert_moves(
        "Intro\n\n    one\n    two\n\nAfter\n",
        "Target\n",
        "one",
        "Intro\n\nAfter\n",
        "Target\n\n    one\n    two\n\n^{a}\n",
    );
}

#[test]
fn a_move_that_would_change_a_remaining_block_is_refused() {
    // "2." cannot interrupt a paragraph, so it would stop being a list item.
    assert_move_refused("Para\n1. child\n2. sibling\n", "Target\n", "child");
    // The two paragraphs would become one.
    assert_move_refused("Para\n```\nchild\n```\nMore\n", "Target\n", "```");
    // "---" would turn the paragraph above into a heading.
    assert_move_refused("Para\n- child\n---\n", "Target\n", "child");
}

#[test]
fn an_item_on_its_parents_marker_line_is_refused() {
    let source = "- - child\n  - sibling\n";
    let notes = Notes::new(source, "Target\n");
    let result = notes.try_move("child", BlockMovePosition::EndOfNote);
    assert_refused(&notes, result);
    assert_eq!(notes.read("src.md"), source);
    assert_eq!(notes.read("dst.md"), "Target\n");
}

#[test]
fn moving_the_only_reference_to_a_footnote_completes() {
    assert_moves(
        "Cited[^1]\n\nOther\n\n[^1]: note\n",
        "Target\n",
        "Cited",
        "Other\n\n[^1]: note\n",
        "Target\n\nCited[^1] ^{a}\n",
    );
}

// ------------------------------------------------------------------- extraction

#[test]
fn extracting_a_nested_item_keeps_the_list_around_it() {
    let notes = Notes::new("- parent\n\t- child\n\t\t- grand\n\t- sibling\n", "");
    notes.extract("- child", "Fresh").unwrap();
    assert_eq!(
        notes.read("src.md"),
        "- parent\n\t- ![[Fresh]]\n\t- sibling\n"
    );
    let fresh = notes.read("Fresh.md");
    assert!(
        fresh.starts_with("- child ^") && fresh.ends_with("\n\t- grand\n"),
        "{fresh:?}"
    );
}

#[test]
fn extracting_a_top_level_item_keeps_it_out_of_the_item_above() {
    let notes = Notes::new("1. above\r\n2. child\r\n3. below\r\n", "");
    notes.extract("child", "Fresh").unwrap();
    assert_eq!(
        notes.read("src.md"),
        "1. above\r\n2. ![[Fresh]]\r\n3. below\r\n"
    );
}

#[test]
fn extracting_an_indented_code_block_leaves_a_working_embed() {
    let notes = Notes::new("Intro\n\n    one\n    two\n\nAfter\n", "");
    notes.extract("one", "Fresh").unwrap();
    assert_eq!(notes.read("src.md"), "Intro\n\n![[Fresh]]\n\nAfter\n");
    assert!(notes.read("Fresh.md").starts_with("    one\n    two"));
}

#[test]
fn extracting_a_heading_keeps_the_nesting_of_an_indented_list_under_it() {
    let notes = Notes::new("## Head\n\n  - first\n  - second\n", "");
    notes.extract("Head", "Fresh").unwrap();
    let fresh = notes.read("Fresh.md");
    assert!(fresh.contains("\n\n  - first\n  - second"), "{fresh:?}");
}

#[test]
fn an_extraction_that_would_join_two_paragraphs_is_refused() {
    let source = "Para\n```\nchild\n```\nMore\n";
    let notes = Notes::new(source, "");
    let result = notes.extract("```", "Fresh");
    assert_refused(&notes, result);
    assert_eq!(notes.read("src.md"), source);
    assert!(!notes.vault.path().join("Fresh.md").exists());
}

#[test]
fn extracting_a_heading_takes_the_text_after_its_last_nested_item() {
    let notes = Notes::new("## Head\n\n- a\n  - x\n\n  more\n", "");
    notes.extract("Head", "Fresh").unwrap();
    let fresh = notes.read("Fresh.md");
    assert!(fresh.contains("- a\n  - x\n\n  more"), "{fresh:?}");
}

// ------------------------------------------------------- what arrives (two copies)

#[test]
fn moving_a_nested_item_with_children_completes() {
    assert_moves(
        "- parent\n    - child\n        - grand\n",
        "Target\n",
        "- child",
        "- parent\n",
        "Target\n\n- child ^{a}\n    - grand\n",
    );
}

#[test]
fn moving_a_child_into_a_destination_that_ends_inside_a_list_completes() {
    assert_moves(
        "- parent\n  - child\n",
        "- one\n  - two\n",
        "- child",
        "- parent\n",
        "- one\n  - two\n\n- child ^{a}\n",
    );
}

#[test]
fn a_destination_ending_in_an_unclosed_fence_or_comment_is_refused() {
    for destination in [
        "Target\n\n```\ncode\n",
        "Target\r\n\r\n~~~\r\ncode",
        "Target\n\n%% note\n",
        "Target\n\n<!-- note\n",
    ] {
        for source in ["Moved\n\nStays\n", "- Moved\n- stays\n", "> Moved\n"] {
            assert_move_refused(source, destination, "Moved");
        }
    }
    // The moved fence would close the destination's.
    assert_move_refused("```\nMoved\n```\n", "```\ncode\n", "```");
}

#[test]
fn an_indented_code_block_is_not_moved_into_a_list() {
    assert_move_refused("    code\n", "- one\n", "code");
}

#[test]
fn a_move_after_an_item_that_would_renest_its_siblings_is_refused() {
    let notes = Notes::new("- moved\n", "- a\n  - b\n  - c\n");
    let after = notes.block("dst.md", "- b");
    let result = notes.try_move("moved", BlockMovePosition::After(after));
    assert_refused(&notes, result);
    assert_eq!(notes.read("src.md"), "- moved\n");
    assert_eq!(notes.read("dst.md"), "- a\n  - b\n  - c\n");
}

#[test]
fn a_move_after_an_item_and_under_a_heading_inside_a_list_completes() {
    let notes = Notes::new("- moved\n", "- a\r\n- b\r\n");
    let after = notes.block("dst.md", "- a");
    let anchor = notes
        .try_move("moved", BlockMovePosition::After(after))
        .unwrap();
    assert_eq!(
        notes.read("dst.md"),
        format!("- a\r\n\r\n- moved ^{anchor}\r\n\r\n- b\r\n")
    );

    let notes = Notes::new("- moved\n", "# Head\n\n- a\n  - b\n\n# Next\n");
    let anchor = notes
        .try_move("moved", BlockMovePosition::UnderHeading("Head".into()))
        .unwrap();
    assert_eq!(
        notes.read("dst.md"),
        format!("# Head\n\n- a\n  - b\n\n- moved ^{anchor}\n\n# Next\n")
    );
}

#[test]
fn a_block_that_cannot_take_an_anchor_is_refused() {
    // The anchor would go after the closing fence and leave the fence open.
    assert_move_refused("- ```\n  code\n  ```\n- stays\n", "Target\n", "```");
}

#[test]
fn a_change_inside_a_list_item_is_refused() {
    // Removing the child would turn "Para" above the rule into a heading.
    assert_move_refused("- p\n  Para\n  - child\n  ---\n", "Target\n", "child");
    // With the tab after the marker, dedenting would turn the item's code into a heading.
    assert_move_refused("  -\tmoved\n\n\t\t# code\n", "Target\n", "moved");
}

#[test]
fn a_moved_item_keeps_the_code_and_quote_inside_it() {
    assert_moves(
        "- p\n  - child\n\n    ```\n    a > b <tag>\n    ```\n\n    > quoted\n  - sib\n",
        "Target\n",
        "child",
        "- p\n  - sib\n",
        "Target\n\n- child\n\n  ```\n  a > b <tag>\n  ```\n\n  > quoted ^{a}\n",
    );
}
