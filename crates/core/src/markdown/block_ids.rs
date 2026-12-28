//! Block IDs in rendered notes.

use comrak::nodes::NodeValue;

use super::{Node, is_block_id};

/// Leaves the `^id` that names a block out of what is shown, as Obsidian does.
pub(super) fn hide_block_ids<'a>(root: Node<'a>) {
    let ends: Vec<Node<'a>> = root
        .descendants()
        .filter(|node| {
            matches!(
                node.data.borrow().value,
                NodeValue::Paragraph | NodeValue::Heading(_)
            )
        })
        .filter_map(|node| node.last_child())
        .collect();
    for last in ends {
        let mut data = last.data.borrow_mut();
        let NodeValue::Text(text) = &mut data.value else {
            continue;
        };
        let start = text.rfind(char::is_whitespace).map_or(0, |at| {
            at + text[at..].chars().next().map_or(1, char::len_utf8)
        });
        // With nothing before it, the ID is its own word only at the start of a line.
        let alone = start == 0
            && last.previous_sibling().is_some_and(|before| {
                !matches!(
                    before.data.borrow().value,
                    NodeValue::SoftBreak | NodeValue::LineBreak
                )
            });
        if !alone && is_block_id(&text[start..]) {
            let kept = text[..start].trim_end().to_string();
            *text = kept.into();
        }
    }
}
