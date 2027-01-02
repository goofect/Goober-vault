use super::*;

fn edit(from: u32, to: u32, insert: &str) -> SourceEdit {
    SourceEdit {
        from,
        to,
        insert: insert.into(),
    }
}

fn block<'a>(parse: &'a LiveParse, kind: &str, n: usize) -> &'a LiveBlock {
    parse
        .blocks
        .iter()
        .filter(|b| b.kind == kind)
        .nth(n)
        .unwrap()
}

#[test]
fn blocks_are_in_editor_coordinates_with_anchors_and_sections() {
    let text =
        "# Alpha\n\nIntro text.\n\n## Entry\n\n- [ ] item ^b1\n- [x] done\n\n# Topic\n\nEnd.\n";
    let doc = LiveDoc::new(text, 1).unwrap();
    let parse = doc.parse();
    assert_eq!(parse.revision, 1);
    let alpha = block(&parse, "heading", 0);
    assert_eq!((alpha.from, alpha.heading_level), (0, Some(1)));
    let topic = block(&parse, "heading", 2);
    assert_eq!(alpha.section_to, Some(topic.from));
    let entry = block(&parse, "heading", 1);
    assert_eq!(entry.heading_level, Some(2));
    assert_eq!(entry.heading_path.as_deref(), Some("Alpha#Entry"));
    assert_eq!(entry.section_to, Some(topic.from));
    assert_eq!(topic.section_to, Some(text.len() as u32));
    let task = parse
        .blocks
        .iter()
        .find(|b| b.anchor.as_deref() == Some("b1"))
        .unwrap();
    assert_eq!(
        &text[task.from as usize..task.to as usize],
        "- [ ] item ^b1"
    );
    assert_eq!(task.task_status.as_deref(), Some(" "));
    assert!(task.parent.is_some());
}

#[test]
fn an_underlined_line_that_starts_like_a_tag_has_the_level_of_its_underline() {
    let text = "## Alpha\n\n#entry\n---\n\nText.\n\n##topic\n===\n";
    let parse = LiveDoc::new(text, 1).unwrap().parse();
    let headings = [0, 1, 2].map(|n| block(&parse, "heading", n));
    assert_eq!(
        headings.map(|heading| heading.heading_level),
        [Some(2), Some(2), Some(1)]
    );
    assert_eq!(headings[0].section_to, Some(headings[1].from));
    assert_eq!(headings[1].section_to, Some(headings[2].from));
}

#[test]
fn live_parse_exposes_core_view_ordinals_when_front_matter_terminators_differ() {
    let source = "---\nitem: value\n\n  ```view\nignored\n  ```\n...\n```view\nitem\n```\n";
    let parse = LiveDoc::new(source, 1).unwrap().parse();
    assert_eq!(
        parse.view_blocks,
        [
            source.find("  ```view").unwrap() as u32,
            source.rfind("```view").unwrap() as u32
        ]
    );
}

#[test]
fn crlf_bom_and_wide_characters_map_to_editor_positions() {
    // Editor text: "é 😀\n\nItem ^a1\n" (no BOM, LF); the file has a BOM and CRLF.
    let text = "\u{feff}é 😀\r\n\r\nItem ^a1\r\n";
    let doc = LiveDoc::new(text, 1).unwrap();
    let parse = doc.parse();
    let item = parse
        .blocks
        .iter()
        .find(|b| b.anchor.as_deref() == Some("a1"))
        .unwrap();
    let editor: Vec<u16> = "é 😀\n\nItem ^a1\n".encode_utf16().collect();
    assert_eq!(
        String::from_utf16(&editor[item.from as usize..item.to as usize]).unwrap(),
        "Item ^a1"
    );
}

#[test]
fn large_note_edits_reparse_with_current_revision_and_anchor_ranges() {
    let body = std::iter::repeat_n("item", 10_000)
        .collect::<Vec<_>>()
        .join(" ");
    let source = format!("# Topic\n\n{body}\n\nEntry ^entry\n");
    let mut doc = LiveDoc::new(&source, 1).unwrap();
    let entry = source.find("Entry").unwrap() as u32;

    doc.apply(&[vec![edit(entry, entry, "updated ")]], 2)
        .unwrap();

    assert_eq!(doc.revision(), 2);
    assert!(doc.source().ends_with("updated Entry ^entry\n"));
    let parse = doc.parse();
    assert_eq!(parse.revision, 2);
    let block = parse
        .blocks
        .iter()
        .find(|block| block.anchor.as_deref() == Some("entry"))
        .unwrap();
    assert!(block.to as usize <= doc.map.editor_utf16_len());
    let editor_text = doc.map.editor_text();
    assert_eq!(
        &editor_text[block.from as usize..block.to as usize],
        "updated Entry ^entry"
    );
}

#[test]
fn batches_apply_to_exact_bytes_and_stale_revisions_are_refused() {
    let mut doc = LiveDoc::new("Alpha\r\n\r\nEntry ^e1\r\n", 1).unwrap();
    // Two transactions: insert a paragraph, then edit inside the anchored block.
    doc.apply(
        &[vec![edit(6, 6, "\nNew\n")], vec![edit(12, 17, "Item")]],
        2,
    )
    .unwrap();
    assert_eq!(doc.source(), "Alpha\r\n\r\nNew\r\n\r\nItem ^e1\r\n");
    assert_eq!(doc.parse().revision, 2);
    assert_eq!(
        doc.apply(&[vec![edit(0, 0, "x")]], 2),
        Err(LiveError::StaleRevision { current: 2, got: 2 })
    );
    // A failing batch leaves the document as it was.
    assert!(doc.apply(&[vec![edit(0, 999, "")]], 3).is_err());
    assert_eq!(doc.source(), "Alpha\r\n\r\nNew\r\n\r\nItem ^e1\r\n");
    assert_eq!(doc.revision(), 2);
}

#[test]
fn random_edits_keep_the_live_text_equal_to_the_editor_text() {
    // A CRLF file: the editor model is LF; the live source must stay CRLF throughout.
    let mut doc = LiveDoc::new("# Alpha\r\n\r\n- item ^a\r\n\r\nText é😀\r\n", 1).unwrap();
    let mut model: Vec<u16> = "# Alpha\n\n- item ^a\n\nText é😀\n"
        .encode_utf16()
        .collect();
    let mut seed = 17u64;
    let mut next = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n.max(1)
    };
    let inserts = ["x", "\n", "- ", "# ", "^b ", "\n\n", "", "ü"];
    let mut revision = 1;
    while revision < 300 {
        let len = model.len() as u64;
        let from = next(len + 1) as usize;
        let to = (from + next(3) as usize).min(model.len());
        let text = String::from_utf16_lossy(&model);
        // Skip edits that would cut a surrogate pair; the editor never makes them.
        if String::from_utf16(&model[..from]).is_err() || String::from_utf16(&model[to..]).is_err()
        {
            continue;
        }
        let insert = inserts[next(inserts.len() as u64) as usize];
        revision += 1;
        doc.apply(&[vec![edit(from as u32, to as u32, insert)]], revision)
            .unwrap();
        model.splice(from..to, insert.encode_utf16());
        assert_eq!(
            doc.map.editor_text(),
            String::from_utf16(&model).unwrap(),
            "after {text:?}"
        );
        assert!(
            !doc.source().replace("\r\n", "").contains('\n'),
            "line endings stay CRLF"
        );
        let parse = doc.parse();
        assert!(
            parse
                .blocks
                .iter()
                .all(|b| b.from <= b.to && b.to as usize <= model.len())
        );
    }
}
