use super::*;
use crate::source_offset::apply_editor_batches;

const TWO: &str =
    "shared\n\n<!-- page: Alpha -->\n\n## Heading\n\nfirst\n\n<!-- page: Beta -->\n\nsecond\n";

fn names(text: &str) -> Vec<String> {
    analyze(text)
        .page_breaks
        .into_iter()
        .map(|page| page.name)
        .collect()
}

fn after(text: &str, op: PageOp) -> String {
    let edits = edit_pages(text, &op).unwrap();
    apply_editor_batches(text, &[edits]).unwrap()
}

#[test]
fn a_page_line_counts_only_at_the_top_level_of_the_note() {
    assert_eq!(names(TWO), ["Alpha", "Beta"]);
    assert_eq!(names("a\n<!-- page: Alpha -->\nb\n"), ["Alpha"]);
    assert_eq!(names("<!-- page: Alpha -->\r\nb\r\n"), ["Alpha"]);
    assert_eq!(names("\u{feff}<!-- page: Alpha -->\nb\n"), ["Alpha"]);
    for text in [
        "```\n<!-- page: Alpha -->\n```\n",
        "- item\n\n  <!-- page: Alpha -->\n",
        "> <!-- page: Alpha -->\n",
        "text <!-- page: Alpha -->\n",
        "<!--\npage: Alpha -->\n",
        "<!-- page: Alpha --> more\n",
        "<!-- page:  -->\n",
        "<!-- note -->\n",
    ] {
        assert_eq!(names(text), Vec::<String>::new(), "{text:?}");
    }
}

#[test]
fn a_heading_section_ends_at_a_page_line() {
    let analysis = analyze("# Top\n\n## One\n\na\n\n<!-- page: Alpha -->\n\nb\n\n### Deep\n\nc\n");
    let parent = |line: u32| {
        analysis
            .blocks
            .iter()
            .find(|block| block.line_start == line)
            .unwrap()
            .parent_ordinal
    };
    assert_eq!(parent(5), Some(1));
    // Neither the page line nor what follows it sits under a heading of the page before.
    assert_eq!(parent(7), None);
    assert_eq!(parent(9), None);
    assert_eq!(parent(11), None);
    assert_eq!(parent(13), Some(5));
    // Links still name a heading by the headings above it.
    let deep = analysis.blocks[5].heading_path.as_deref();
    assert_eq!(deep, Some("Top#One#Deep"));
}

#[test]
fn pages_are_added_at_the_end_or_before_a_line() {
    let add = |text: &str, at| {
        after(
            text,
            PageOp::Add {
                name: "Gamma".into(),
                at,
            },
        )
    };
    assert_eq!(add("", None), "<!-- page: Gamma -->\n\n");
    assert_eq!(add("body", None), "body\n\n<!-- page: Gamma -->\n\n");
    assert_eq!(add("body\n", None), "body\n\n<!-- page: Gamma -->\n\n");
    assert_eq!(names(&add(TWO, None)), ["Alpha", "Beta", "Gamma"]);
    assert_eq!(
        add("one\ntwo\n", Some(5)),
        "one\n\n<!-- page: Gamma -->\n\ntwo\n"
    );
    // Never above the front matter.
    assert_eq!(
        add("---\na: 1\n---\ntext\n", Some(0)),
        "---\na: 1\n---\n\n<!-- page: Gamma -->\n\ntext\n"
    );
}

#[test]
fn pages_are_renamed_moved_joined_and_deleted() {
    assert_eq!(
        after(
            TWO,
            PageOp::Rename {
                index: 1,
                name: "Gamma".into()
            }
        ),
        TWO.replace("Beta", "Gamma")
    );
    let moved = after(TWO, PageOp::Move { index: 1, to: 0 });
    assert_eq!(
        moved,
        "shared\n\n<!-- page: Beta -->\n\nsecond\n\n<!-- page: Alpha -->\n\n## Heading\n\nfirst\n"
    );
    assert_eq!(after(&moved, PageOp::Move { index: 1, to: 0 }), TWO);
    assert_eq!(
        after(TWO, PageOp::Join { index: 1 }),
        "shared\n\n<!-- page: Alpha -->\n\n## Heading\n\nfirst\n\nsecond\n"
    );
    assert_eq!(
        after(TWO, PageOp::Delete { index: 0 }),
        "shared\n\n<!-- page: Beta -->\n\nsecond\n"
    );
}

#[test]
fn a_change_the_note_would_not_take_is_refused() {
    let add = |text: &str, name: &str| {
        edit_pages(
            text,
            &PageOp::Add {
                name: name.into(),
                at: None,
            },
        )
    };
    assert!(add(TWO, "alpha").is_err());
    assert!(add(TWO, "a --> b").is_err());
    assert!(add(TWO, "a\nb").is_err());
    assert!(add(TWO, " padded").is_err());
    // An unclosed code block would swallow the line.
    assert!(add("```\ncode\n", "Gamma").is_err());
    assert!(edit_pages(TWO, &PageOp::Delete { index: 2 }).is_err());
}

#[test]
fn positions_are_counted_in_editor_units() {
    let text = "😀é\n\n<!-- page: Alpha -->\n\nb\n";
    assert_eq!(
        after(
            text,
            PageOp::Rename {
                index: 0,
                name: "Beta".into()
            }
        ),
        text.replace("Alpha", "Beta")
    );
}
