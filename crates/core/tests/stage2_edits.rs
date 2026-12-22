//! Stage 2 edits through a real session: what the files look like afterwards.

use notes_core::block_ops::{BlockMoveDestination, BlockMovePosition};
use notes_core::metadata::{PropertyPatch, PropertyTarget};
use notes_core::note::SaveOutcome;
use notes_core::session::VaultSession;
use std::fs;

fn open(files: &[(&str, &str)]) -> (VaultSession, tempfile::TempDir, tempfile::TempDir) {
    let vault = tempfile::tempdir().unwrap();
    let index = tempfile::tempdir().unwrap();
    for (name, text) in files {
        if let Some(parent) = std::path::Path::new(name).parent() {
            fs::create_dir_all(vault.path().join(parent)).unwrap();
        }
        fs::write(vault.path().join(name), text).unwrap();
    }
    let session = VaultSession::open(vault.path(), index.path(), |_| {}).unwrap();
    (session, vault, index)
}

fn text(vault: &tempfile::TempDir, name: &str) -> String {
    fs::read_to_string(vault.path().join(name)).unwrap()
}

#[test]
fn task_toggle_uses_the_declared_complete_character() {
    let vault = tempfile::tempdir().unwrap();
    let index = tempfile::tempdir().unwrap();
    fs::write(vault.path().join("A.md"), "- [?] One item\n").unwrap();
    fs::create_dir_all(vault.path().join(".notes-app")).unwrap();
    fs::write(
        vault.path().join(".notes-app/tasks.json"),
        r#"[
          {"char":"?","label":"Open","counts":"open"},
          {"char":"!","label":"Complete","counts":"complete"},
          {"char":"~","label":"Cancelled","counts":"excluded"}
        ]"#,
    )
    .unwrap();
    let session = VaultSession::open(vault.path(), index.path(), |_| {}).unwrap();
    let blocks = session.blocks("A.md").unwrap();
    let task = blocks
        .blocks
        .iter()
        .find(|block| block.kind == "task")
        .unwrap();
    let completed = session
        .toggle_task("A.md", &blocks.revision, &task.block.block_id)
        .unwrap();
    let completed_revision = match completed {
        SaveOutcome::Saved { revision } => revision,
        other => panic!("expected task save, got {other:?}"),
    };
    assert_eq!(text(&vault, "A.md"), "- [!] One item\n");

    // The handle went with the text it was read from.
    assert!(
        session
            .toggle_task("A.md", &completed_revision, &task.block.block_id)
            .is_err()
    );
    // The index lists the new text shortly after the save.
    let started = std::time::Instant::now();
    let blocks = loop {
        let blocks = session.blocks("A.md").unwrap();
        if blocks.revision.hash == completed_revision.hash {
            break blocks;
        }
        assert!(
            started.elapsed().as_secs() < 60,
            "the index never caught up"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let task = blocks
        .blocks
        .iter()
        .find(|block| block.kind == "task")
        .unwrap();

    let reopened = session
        .toggle_task("A.md", &completed_revision, &task.block.block_id)
        .unwrap();
    assert!(
        matches!(reopened, SaveOutcome::Saved { .. }),
        "{reopened:?}"
    );
    assert_eq!(text(&vault, "A.md"), "- [ ] One item\n");
}

#[test]
fn adding_a_heading_property_keeps_spacing_and_existing_properties_attached() {
    for (source, expected) in [
        ("# H\n\npara\n", "# H\nk:: v\n\npara\n"),
        ("# H\npara\n", "# H\nk:: v\n\npara\n"),
        ("# H", "# H\nk:: v"),
        ("# H\r\n\r\npara\r\n", "# H\r\nk:: v\r\n\r\npara\r\n"),
        // Added to the existing property paragraph, not split from it.
        (
            "# H\nfixture_value:: a\n\ntext\n",
            "# H\nfixture_value:: a\nk:: v\n\ntext\n",
        ),
    ] {
        let (session, vault, _index) = open(&[("A.md", source)]);
        let blocks = session.blocks("A.md").unwrap();
        let heading = blocks.blocks.iter().find(|b| b.kind == "heading").unwrap();
        session
            .patch_property(
                "A.md",
                &blocks.revision,
                PropertyTarget::Block(heading.block.block_id.clone()),
                "k",
                PropertyPatch::Add("v".into()),
            )
            .unwrap();
        assert_eq!(text(&vault, "A.md"), expected, "{source:?}");
    }
}

#[test]
fn making_a_parent_list_item_portable_anchors_the_parent_line() {
    let (session, vault, _index) = open(&[("A.md", "- item\n  - nested\n- other\n")]);
    let blocks = session.blocks("A.md").unwrap();
    let parent = blocks
        .blocks
        .iter()
        .find(|b| b.kind == "list_item" && b.line == 1)
        .unwrap();
    session
        .make_block_portable("A.md", &blocks.revision, &parent.block.block_id)
        .unwrap();
    let after = text(&vault, "A.md");
    let lines: Vec<_> = after.lines().collect();
    assert!(lines[0].starts_with("- item ^"), "{after:?}");
    assert_eq!(lines[1], "  - nested");
}

#[test]
fn a_standalone_anchor_adds_no_blank_line() {
    let (session, vault, _index) = open(&[("A.md", "> quote\n\nNext\n")]);
    let blocks = session.blocks("A.md").unwrap();
    let quote = blocks.blocks.iter().find(|b| b.kind == "quote").unwrap();
    session
        .make_block_portable("A.md", &blocks.revision, &quote.block.block_id)
        .unwrap();
    let after = text(&vault, "A.md");
    let lines: Vec<_> = after.split('\n').collect();
    assert_eq!(lines[0], "> quote");
    assert_eq!(lines[1], "");
    assert!(lines[2].starts_with('^'));
    assert_eq!(&lines[3..], ["", "Next", ""], "{after:?}");
}

#[test]
fn moving_a_block_leaves_one_blank_line_and_keeps_the_destination_ending() {
    let (session, vault, _index) = open(&[
        ("S.md", "Intro.\r\n\r\nMove me.\r\n\r\nTail.\r\n"),
        ("D.md", "Dest.\n"),
    ]);
    let source = session.blocks("S.md").unwrap();
    let moved = source.blocks.iter().find(|b| b.line == 3).unwrap();
    let destination = session.blocks("D.md").unwrap();
    let plan = session
        .plan_block_move(
            &moved.block,
            BlockMoveDestination {
                note: "D.md".into(),
                position: BlockMovePosition::EndOfNote,
            },
            &source.revision,
            &destination.revision,
        )
        .unwrap();
    session.commit_block_move(plan).unwrap();
    assert_eq!(text(&vault, "S.md"), "Intro.\r\n\r\nTail.\r\n");
    let destination = text(&vault, "D.md");
    assert!(
        destination.starts_with("Dest.\n\nMove me. ^"),
        "{destination:?}"
    );
    assert!(destination.ends_with('\n'), "{destination:?}");
}

fn move_line(
    session: &VaultSession,
    source: &str,
    line: u32,
    destination: &str,
) -> notes_core::block_ops::BlockMoveReport {
    let from = session.blocks(source).unwrap();
    let block = from.blocks.iter().find(|b| b.line == line).unwrap();
    let to = session.blocks(destination).unwrap();
    let plan = session
        .plan_block_move(
            &block.block,
            BlockMoveDestination {
                note: destination.into(),
                position: BlockMovePosition::EndOfNote,
            },
            &from.revision,
            &to.revision,
        )
        .unwrap();
    session.commit_block_move(plan).unwrap()
}

#[test]
fn moving_the_last_block_leaves_no_trailing_blank_line() {
    let (session, vault, _index) = open(&[("S.md", "Keep.\n\nMove me.\n"), ("D.md", "Dest.\n")]);
    move_line(&session, "S.md", 3, "D.md");
    assert_eq!(text(&vault, "S.md"), "Keep.\n");
}

#[test]
fn moving_into_an_empty_note_ends_it_with_a_line_break() {
    let (session, vault, _index) = open(&[("S.md", "Move me.\n\nKeep.\n"), ("D.md", "")]);
    move_line(&session, "S.md", 1, "D.md");
    let destination = text(&vault, "D.md");
    assert!(destination.starts_with("Move me. ^"), "{destination:?}");
    assert!(destination.ends_with('\n'), "{destination:?}");
}

#[test]
fn a_moved_block_is_followed_through_an_angle_bracket_link() {
    let (session, vault, _index) = open(&[
        ("My Note.md", "Move me. ^mv\n"),
        ("D.md", "Dest.\n"),
        ("R.md", "a [x](<My Note.md#^mv>)\nb [x](My%20Note.md#^mv)\n"),
    ]);
    move_line(&session, "My Note.md", 1, "D.md");
    assert_eq!(text(&vault, "R.md"), "a [x](<D.md#^mv>)\nb [x](D.md#^mv)\n");
}

#[test]
fn extracting_a_heading_makes_a_note_beside_the_source_and_leaves_an_embed() {
    let (session, vault, _index) = open(&[
        (
            "Folder/Source.md",
            "# Alpha\n\n## Topic\n\nBody text.\n\n## Other\n\nKeep.\n",
        ),
        ("Ref.md", "See [[Source#Alpha#Topic]].\n"),
    ]);
    let blocks = session.blocks("Folder/Source.md").unwrap();
    let topic = blocks
        .blocks
        .iter()
        .find(|block| block.kind == "heading" && block.line == 3)
        .unwrap();
    let plan = session
        .plan_block_extract(&topic.block, None, "Topic", &blocks.revision, &[])
        .unwrap();
    assert_eq!(plan.summary.destination, "Folder/Topic.md");
    assert!(
        !vault.path().join("Folder/Topic.md").exists(),
        "plan writes nothing"
    );
    session.commit_block_extract(plan).unwrap();

    let source = text(&vault, "Folder/Source.md");
    assert!(source.contains("## Topic\n"), "{source:?}");
    assert!(source.contains("![[Topic]]"), "{source:?}");
    assert!(!source.contains("Body text."), "{source:?}");
    assert!(source.contains("## Other\n\nKeep."), "{source:?}");
    assert!(text(&vault, "Folder/Topic.md").contains("Body text."));
    let referrer = text(&vault, "Ref.md");
    assert_eq!(referrer, "See [[Folder/Topic#Topic]].\n");
}

#[test]
fn extracting_refuses_a_taken_destination_and_a_stale_source() {
    let (session, vault, _index) = open(&[
        ("Source.md", "# Alpha\n\nBody text.\n"),
        ("Topic.md", "Existing.\n"),
    ]);
    let blocks = session.blocks("Source.md").unwrap();
    let heading = &blocks.blocks[0];
    let taken = session
        .plan_block_extract(&heading.block, None, "Topic", &blocks.revision, &[])
        .unwrap_err();
    assert_eq!(taken.code(), "already_exists");
    assert_eq!(text(&vault, "Topic.md"), "Existing.\n");

    for bad in ["", "a/b", "a\nb"] {
        assert!(
            session
                .plan_block_extract(&heading.block, None, bad, &blocks.revision, &[])
                .is_err(),
            "{bad:?}"
        );
    }

    let plan = session
        .plan_block_extract(&heading.block, None, "Fresh", &blocks.revision, &[])
        .unwrap();
    fs::write(vault.path().join("Source.md"), "# Alpha\n\nChanged.\n").unwrap();
    let stale = session.commit_block_extract(plan).unwrap_err();
    assert_eq!(stale.code(), "stale_plan");
    assert!(!vault.path().join("Fresh.md").exists());
    assert_eq!(text(&vault, "Source.md"), "# Alpha\n\nChanged.\n");
}

fn heading_at(blocks: &notes_core::NoteBlocks, line: u32) -> &notes_core::IndexedBlock {
    blocks
        .blocks
        .iter()
        .find(|block| block.kind == "heading" && block.line == line)
        .unwrap()
}

#[test]
fn the_embed_names_the_destination_file_stem_when_a_template_changes_the_name() {
    let (session, vault, _index) = open(&[
        (
            ".notes-app/schemas/entry.json",
            r##"{"$id":"entry","x-notes":{"constructor":{"path":"Entries/{{slug}}.md","body":"# {{title}}\n"}}}"##,
        ),
        ("Source.md", "# Alpha\n\n## Big Topic\n\nBody text.\n"),
    ]);
    let blocks = session.blocks("Source.md").unwrap();
    let topic = heading_at(&blocks, 3);
    let plan = session
        .plan_block_extract(
            &topic.block,
            Some("entry"),
            "Big Topic",
            &blocks.revision,
            &[],
        )
        .unwrap();
    assert_eq!(plan.summary.destination, "Entries/big-topic.md");
    assert_eq!(plan.summary.embed_name, "big-topic");
    session.commit_block_extract(plan).unwrap();

    assert!(text(&vault, "Source.md").contains("![[big-topic]]"));
    assert!(text(&vault, "Entries/big-topic.md").contains("Body text."));
}

#[test]
fn the_preview_lists_inherited_values_and_carry_over_writes_the_chosen_ones() {
    let (session, vault, _index) = open(&[(
        "Source.md",
        "---\nowner: Alpha\n---\n# Group\nstatus:: open\n\n## Topic\n\nBody text.\n",
    )]);
    let blocks = session.blocks("Source.md").unwrap();
    let topic = heading_at(&blocks, 7);
    let plan = session
        .plan_block_extract(&topic.block, None, "Topic", &blocks.revision, &[])
        .unwrap();
    let keys = plan
        .summary
        .inherited
        .iter()
        .map(|value| (value.key.as_str(), value.carriable))
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        [("status", true), ("owner", true)],
        "{:?}",
        plan.summary
    );
    assert!(
        plan.summary.carry_over.is_empty(),
        "nothing is copied by default"
    );
    session.commit_block_extract(plan).unwrap();
    assert!(!text(&vault, "Topic.md").contains("owner"));
    assert!(!text(&vault, "Topic.md").contains("status"));
}

#[test]
fn carry_over_writes_selected_inherited_values_and_refuses_unknown_keys() {
    let (session, vault, _index) = open(&[(
        "Source.md",
        "---\nowner: Alpha\n---\n# Group\nstatus:: open\n\n## Topic\n\nBody text.\n",
    )]);
    let blocks = session.blocks("Source.md").unwrap();
    let topic = heading_at(&blocks, 7);
    let refused = session
        .plan_block_extract(
            &topic.block,
            None,
            "Topic",
            &blocks.revision,
            &["nope".into()],
        )
        .unwrap_err();
    assert_eq!(refused.code(), "unsafe_patch");

    let plan = session
        .plan_block_extract(
            &topic.block,
            None,
            "Topic",
            &blocks.revision,
            &["owner".into()],
        )
        .unwrap();
    assert_eq!(plan.summary.carry_over, ["owner"]);
    session.commit_block_extract(plan).unwrap();
    let created = text(&vault, "Topic.md");
    assert!(created.starts_with("---\n"), "{created:?}");
    assert!(created.contains("owner"), "{created:?}");
    assert!(created.contains("Alpha"), "{created:?}");
    assert!(!created.contains("status"), "{created:?}");
    assert!(
        created.find("owner").unwrap() < created.find("# Topic").unwrap(),
        "front matter stays above the title: {created:?}"
    );
    assert!(created.contains("Body text."), "{created:?}");
}

#[test]
fn the_preview_names_promoted_edges_that_depended_on_an_ancestor_scope() {
    let (session, _vault, _index) = open(&[
        (
            ".notes-app/predicates.json",
            r#"{"represents":{"promote":[{"where":"property(\"role\") == \"summary\""}]}}"#,
        ),
        (
            "Source.md",
            "# Group\nrole:: summary\n\n## Topic\n\nSee [[Beta]].\n",
        ),
        ("Beta.md", "Target.\n"),
    ]);
    let blocks = session.blocks("Source.md").unwrap();
    let topic = heading_at(&blocks, 4);
    let plan = session
        .plan_block_extract(&topic.block, None, "Topic", &blocks.revision, &[])
        .unwrap();
    assert_eq!(
        plan.summary.lost_promoted_edges.len(),
        1,
        "{:?}",
        plan.summary
    );
    assert_eq!(plan.summary.lost_promoted_edges[0].predicate, "represents");
    assert_eq!(plan.summary.lost_promoted_edges[0].target_text, "Beta");

    let carried = session
        .plan_block_extract(
            &topic.block,
            None,
            "Topic",
            &blocks.revision,
            &["role".into()],
        )
        .unwrap();
    assert!(
        carried.summary.lost_promoted_edges.is_empty(),
        "carrying the value keeps the scope: {:?}",
        carried.summary
    );
}
