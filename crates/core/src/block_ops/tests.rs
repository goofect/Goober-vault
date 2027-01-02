use super::drive::{
    destination_has_anchor, moved_fingerprints, record_identity_transition, report_for,
};
#[cfg(unix)]
use super::journal::create_only_hash_after_check;
use super::journal::{journal_path, save_journal};
use super::links::mentions_anchor;
use super::recovery::load_journal;
use super::spans::{block_fragment, block_span, descendants, hash};
use super::*;
use crate::catalog::Catalog;
use crate::markdown::analyze;
use crate::vault::Vault;
#[cfg(unix)]
use std::fs::OpenOptions;
use std::path::PathBuf;

struct Fixture {
    _vault_dir: tempfile::TempDir,
    _local_dir: tempfile::TempDir,
    vault: Vault,
    catalog: Catalog,
    index: crate::index::Index,
    source: BlockRef,
    source_revision: Revision,
    destination_revision: Revision,
    journal_dir: PathBuf,
}

impl Fixture {
    fn plan(
        &self,
        source: &BlockRef,
        destination: BlockMoveDestination,
        source_revision: &Revision,
        destination_revision: &Revision,
    ) -> Result<BlockMovePlan> {
        let reader = self.index.reader()?;
        plan_block_move(
            &self.vault,
            &self.catalog,
            &reader,
            source,
            destination,
            source_revision,
            destination_revision,
        )
    }
}

fn fixture(with_referrers: bool) -> Fixture {
    let vault_dir = tempfile::tempdir().unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let source = "Before.\n\nMoved text with [[#^block-a]] ^block-a\n\nSee [[Source#^block-a]].\n";
    let destination = "Destination note.\n\nSee [[Source#^block-a|old]].\n";
    fs::write(vault_dir.path().join("Source.md"), source).unwrap();
    fs::write(vault_dir.path().join("Destination.md"), destination).unwrap();
    if with_referrers {
        fs::write(
            vault_dir.path().join("Referrer.md"),
            "[[Source#^block-a|alias]] and ![[Source#^block-a]].\n",
        )
        .unwrap();
    }
    let vault = Vault::open(vault_dir.path()).unwrap();
    let catalog = Catalog::open(
        vault_dir.path(),
        &local_dir.path().join("catalog-device.json"),
    )
    .unwrap();
    let source_text = vault.read_note("Source.md").unwrap();
    let text = source_text.text().unwrap();
    let analysis = analyze(text);
    let fingerprints = crate::metadata::block_fingerprints("Source.md", text, &analysis);
    let ordinal = analysis
        .blocks
        .iter()
        .position(|block| block.anchor.as_deref() == Some("block-a"))
        .unwrap();
    let source_id = catalog.mint_identity(&fingerprints[ordinal]).unwrap();
    let destination_revision = vault.read_note("Destination.md").unwrap().revision;
    let (mut index, _) = crate::index::Index::open(&local_dir.path().join("index.sqlite")).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let journal_dir = local_dir.path().join("move-journals");
    Fixture {
        _vault_dir: vault_dir,
        _local_dir: local_dir,
        vault,
        catalog,
        index,
        source: BlockRef {
            note: "Source.md".into(),
            block_id: source_id,
        },
        source_revision: source_text.revision,
        destination_revision,
        journal_dir,
    }
}

fn destination() -> BlockMoveDestination {
    BlockMoveDestination {
        note: "Destination.md".into(),
        position: BlockMovePosition::EndOfNote,
    }
}

#[test]
fn extract_heading_to_new_note_shifts_headings_heals_links_and_keeps_block_ids() {
    let vault_dir = tempfile::tempdir().unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let source_text = concat!(
        "## Alpha\r\n\r\n",
        "### Beta\r\n\r\n",
        "Inner text with [[#Other]] ^inside\r\n\r\n",
        "## Other\r\n\r\n",
        "Keep this.\r\n",
    );
    fs::write(vault_dir.path().join("Source.md"), source_text).unwrap();
    fs::write(
            vault_dir.path().join("Referrer.md"),
            "[[Source#Alpha#Beta]] and [[Source#^inside]]. [Heading](Source.md#Alpha#Beta) [Block](Source.md#^inside).\n",
        )
        .unwrap();
    let vault = Vault::open(vault_dir.path()).unwrap();
    let catalog = Catalog::open(
        vault_dir.path(),
        &local_dir.path().join("catalog-device.json"),
    )
    .unwrap();
    let analysis = analyze(source_text);
    let fingerprints = crate::metadata::block_fingerprints("Source.md", source_text, &analysis);
    let root_ordinal = analysis
        .blocks
        .iter()
        .position(|block| block.heading_path.as_deref() == Some("Alpha"))
        .unwrap();
    let moved_ordinals = std::iter::once(root_ordinal)
        .chain(descendants(&analysis, root_ordinal))
        .collect::<Vec<_>>();
    let source_ids = moved_ordinals
        .iter()
        .map(|ordinal| catalog.mint_identity(&fingerprints[*ordinal]).unwrap())
        .collect::<Vec<_>>();
    let source_file = vault.read_note("Source.md").unwrap();
    assert!(source_file.text().unwrap().contains('\r'));
    let (mut index, _) = crate::index::Index::open(&local_dir.path().join("index.sqlite")).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let reader = index.reader().unwrap();
    let source = BlockRef {
        note: "Source.md".into(),
        block_id: source_ids[0].clone(),
    };
    let journal_dir = local_dir.path().join("move-journals");

    let plan = plan_block_extract(
        &vault,
        &catalog,
        &reader,
        BlockExtractRequest {
            source: source.clone(),
            destination: "Folder Name/Alpha.md".into(),
            title: "Alpha".into(),
            skeleton: "# Alpha\n\n".into(),
            expected_source: source_file.revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    assert!(
        plan.journal.destination_after.contains('\r'),
        "{:?}",
        plan.journal.destination_after
    );
    let report = commit_block_extract(&vault, &catalog, &journal_dir, plan).unwrap();

    assert_eq!(report.state, BlockMoveState::Completed);
    let source_after = fs::read_to_string(vault.root().join("Source.md")).unwrap();
    let destination_after = fs::read_to_string(vault.root().join("Folder Name/Alpha.md")).unwrap();
    let referrer_after = fs::read_to_string(vault.root().join("Referrer.md")).unwrap();
    assert!(source_after.contains("## Alpha\r\n\r\n![[Alpha]]"));
    assert!(source_after.contains("## Other\r\n\r\nKeep this."));
    assert!(!source_after.contains("Inner text"));
    assert!(destination_after.contains("# Alpha"));
    assert!(
        destination_after.contains("## Beta\r\n"),
        "{destination_after:?}"
    );
    assert!(!destination_after.contains("### Beta"));
    assert!(!destination_after.contains("## Other"));
    assert!(destination_after.contains("[[Source#Other]]"));
    assert!(referrer_after.contains("[[Folder Name/Alpha#Alpha#Beta]]"));
    assert!(referrer_after.contains("[[Folder Name/Alpha#^inside]]"));
    assert!(referrer_after.contains("[Heading](Folder%20Name/Alpha.md#Alpha#Beta)"));
    assert!(referrer_after.contains("[Block](Folder%20Name/Alpha.md#^inside)"));

    let destination_analysis = analyze(&destination_after);
    let destination_fingerprints = crate::metadata::block_fingerprints(
        "Folder Name/Alpha.md",
        &destination_after,
        &destination_analysis,
    );
    let source_after_analysis = analyze(&source_after);
    let source_after_fingerprints =
        crate::metadata::block_fingerprints("Source.md", &source_after, &source_after_analysis);
    let source_placeholder = source_after_analysis
        .blocks
        .iter()
        .position(|block| block.heading_path.as_deref() == Some("Alpha"))
        .unwrap();
    let placeholder_id = catalog
        .identity_for(&source_after_fingerprints[source_placeholder])
        .unwrap()
        .unwrap();
    assert_ne!(
        catalog.resolve_identity(&placeholder_id).unwrap(),
        source_ids[0]
    );
    let mut journal = load_journal(vault.root(), &journal_dir, &report.move_id).unwrap();
    journal.identity_transitioned = false;
    record_identity_transition(vault.root(), &catalog, &journal).unwrap();
    assert_ne!(
        catalog
            .resolve_identity(
                &catalog
                    .identity_for(&source_after_fingerprints[source_placeholder])
                    .unwrap()
                    .unwrap(),
            )
            .unwrap(),
        catalog.resolve_identity(&source_ids[0]).unwrap()
    );
    for (ordinal, source_id) in moved_ordinals.iter().zip(source_ids.iter()) {
        let source_identity = catalog.resolve_identity(source_id).unwrap();
        let destination_ordinal = destination_analysis
            .blocks
            .iter()
            .enumerate()
            .find_map(|(candidate, block)| {
                let same_block = if let Some(anchor) = analysis.blocks[*ordinal].anchor.as_deref() {
                    block.anchor.as_deref() == Some(anchor)
                } else if analysis.blocks[*ordinal].kind == "heading" {
                    block.kind == "heading"
                        && block.heading_path.as_deref().is_some_and(|path| {
                            path.ends_with(
                                analysis.blocks[*ordinal]
                                    .heading_path
                                    .as_deref()
                                    .unwrap()
                                    .rsplit('#')
                                    .next()
                                    .unwrap(),
                            )
                        })
                } else {
                    destination_after[destination_analysis.blocks[candidate].byte_start as usize
                        ..destination_analysis.blocks[candidate].byte_end as usize]
                        .contains("unused")
                };
                same_block.then_some(candidate)
            })
            .unwrap();
        let destination_identity = catalog
            .identity_for(&destination_fingerprints[destination_ordinal])
            .unwrap()
            .unwrap();
        assert_eq!(
            catalog.resolve_identity(&destination_identity).unwrap(),
            source_identity
        );
    }

    let fresh_vault = Vault::open(vault.root()).unwrap();
    assert_eq!(
        fresh_vault
            .resolve_link("Alpha")
            .map(|entry| entry.path.as_str()),
        Some("Folder Name/Alpha.md")
    );
    assert_eq!(
        fresh_vault
            .resolve_link(&crate::markdown::link_name(
                "Folder%20Name/Alpha.md",
                crate::markdown::LinkKind::Markdown,
            ))
            .map(|entry| entry.path.as_str()),
        Some("Folder Name/Alpha.md")
    );
    index.sync_with_catalog(&fresh_vault, &catalog).unwrap();
    let reader = index.reader().unwrap();
    let beta_line = destination_analysis
        .blocks
        .iter()
        .find(|block| block.heading_path.as_deref() == Some("Alpha#Beta"))
        .unwrap()
        .line_start;
    assert_eq!(
        reader
            .fragment_line("Folder Name/Alpha.md", "Alpha#Beta")
            .unwrap(),
        Some(beta_line)
    );
    assert!(
        reader
            .fragment_line("Folder Name/Alpha.md", "^inside")
            .unwrap()
            .is_some()
    );
    let sweep = sweep_block_move(&fresh_vault, &reader, &journal_dir, &report.move_id).unwrap();
    assert!(!sweep.sweep_pending);
    assert!(incomplete_block_moves(&journal_dir).unwrap().is_empty());
}

#[test]
fn extract_preserves_bom_crlf_and_unicode_with_an_empty_skeleton() {
    let vault_dir = tempfile::tempdir().unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let source_text = "\u{feff}## Café 🧩\r\n\r\n### 子 😀\r\n\r\nRésumé text.\r\n";
    fs::write(vault_dir.path().join("Source.md"), source_text).unwrap();
    let vault = Vault::open(vault_dir.path()).unwrap();
    let catalog = Catalog::open(
        vault_dir.path(),
        &local_dir.path().join("catalog-device.json"),
    )
    .unwrap();
    let source_file = vault.read_note("Source.md").unwrap();
    let analysis = analyze(source_text);
    let fingerprints = crate::metadata::block_fingerprints("Source.md", source_text, &analysis);
    let ordinal = analysis
        .blocks
        .iter()
        .position(|block| block.heading_path.as_deref() == Some("Café 🧩"))
        .unwrap();
    let source_id = catalog.mint_identity(&fingerprints[ordinal]).unwrap();
    let (mut index, _) = crate::index::Index::open(&local_dir.path().join("index.sqlite")).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let reader = index.reader().unwrap();
    let journal_dir = local_dir.path().join("move-journals");

    let plan = plan_block_extract(
        &vault,
        &catalog,
        &reader,
        BlockExtractRequest {
            source: BlockRef {
                note: "Source.md".into(),
                block_id: source_id,
            },
            destination: "Extracted.md".into(),
            title: "Café 🧩".into(),
            skeleton: String::new(),
            expected_source: source_file.revision,
            carry_over: Vec::new(),
        },
    )
    .unwrap();

    let report = commit_block_extract(&vault, &catalog, &journal_dir, plan).unwrap();

    assert_eq!(report.state, BlockMoveState::Completed);
    let source_after = fs::read(vault.root().join("Source.md")).unwrap();
    let destination_after = fs::read_to_string(vault.root().join("Extracted.md")).unwrap();
    assert!(source_after.starts_with(b"\xef\xbb\xbf"));
    assert!(
        String::from_utf8(source_after)
            .unwrap()
            .contains("## Café 🧩\r\n\r\n![[Extracted]]")
    );
    assert!(destination_after.starts_with("# Café 🧩\r\n^"));
    assert!(destination_after.contains("## 子 😀\r\n\r\nRésumé text."));
}

#[test]
fn extract_refuses_missing_or_evicted_sources_without_writing() {
    let missing = fixture(false);
    fs::remove_file(missing.vault.root().join("Source.md")).unwrap();
    let reader = missing.index.reader().unwrap();
    let error = plan_block_extract(
        &missing.vault,
        &missing.catalog,
        &reader,
        BlockExtractRequest {
            source: missing.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: String::new(),
            expected_source: missing.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code(), "not_found");
    assert!(!missing.vault.root().join("Extracted.md").exists());
    assert!(
        incomplete_block_moves(&missing.journal_dir)
            .unwrap()
            .is_empty()
    );

    let mut evicted = fixture(false);
    evicted.vault.mark_unavailable_for_test("Source.md");
    fs::remove_file(evicted.vault.root().join("Source.md")).unwrap();
    let reader = evicted.index.reader().unwrap();
    let error = plan_block_extract(
        &evicted.vault,
        &evicted.catalog,
        &reader,
        BlockExtractRequest {
            source: evicted.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: String::new(),
            expected_source: evicted.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code(), "file_unavailable");
    assert!(!evicted.vault.root().join("Extracted.md").exists());
    assert!(
        incomplete_block_moves(&evicted.journal_dir)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn extract_refuses_an_empty_source_note_without_writing() {
    let mut fixture = fixture(false);
    fs::write(fixture.vault.root().join("Source.md"), "").unwrap();
    let source_revision = fixture.vault.read_note("Source.md").unwrap().revision;
    fixture
        .index
        .sync_with_catalog(&fixture.vault, &fixture.catalog)
        .unwrap();
    let reader = fixture.index.reader().unwrap();

    let error = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: String::new(),
            expected_source: source_revision,
            carry_over: Vec::new(),
        },
    )
    .unwrap_err();

    assert_eq!(error.code(), "block_gone");
    assert_eq!(
        fs::read(fixture.vault.root().join("Source.md")).unwrap(),
        b""
    );
    assert!(!fixture.vault.root().join("Extracted.md").exists());
    assert!(
        incomplete_block_moves(&fixture.journal_dir)
            .unwrap()
            .is_empty()
    );
}

#[cfg(unix)]
#[test]
fn extract_refuses_an_unreadable_referrer_without_writing() {
    let fixture = fixture(true);
    let referrer = fixture.vault.root().join("Referrer.md");
    fs::remove_file(&referrer).unwrap();
    fs::create_dir(&referrer).unwrap();
    let reader = fixture.index.reader().unwrap();

    let error = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: String::new(),
            expected_source: fixture.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap_err();

    assert_eq!(error.code(), "io");
    assert!(!fixture.vault.root().join("Extracted.md").exists());
    assert!(
        incomplete_block_moves(&fixture.journal_dir)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn extract_commit_rejects_stale_source_and_referrer_revisions() {
    let source_stale = fixture(false);
    let reader = source_stale.index.reader().unwrap();
    let plan = plan_block_extract(
        &source_stale.vault,
        &source_stale.catalog,
        &reader,
        BlockExtractRequest {
            source: source_stale.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: String::new(),
            expected_source: source_stale.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    let source_path = source_stale.vault.root().join("Source.md");
    fs::write(&source_path, "external edit\n").unwrap();
    let error = commit_block_extract(
        &source_stale.vault,
        &source_stale.catalog,
        &source_stale.journal_dir,
        plan,
    )
    .unwrap_err();
    assert_eq!(error.code(), "stale_plan");
    assert_eq!(fs::read_to_string(source_path).unwrap(), "external edit\n");
    assert!(!source_stale.vault.root().join("Extracted.md").exists());
    assert!(
        incomplete_block_moves(&source_stale.journal_dir)
            .unwrap()
            .is_empty()
    );

    let referrer_stale = fixture(true);
    let reader = referrer_stale.index.reader().unwrap();
    let plan = plan_block_extract(
        &referrer_stale.vault,
        &referrer_stale.catalog,
        &reader,
        BlockExtractRequest {
            source: referrer_stale.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: String::new(),
            expected_source: referrer_stale.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    assert!(
        plan.summary
            .referrers
            .iter()
            .any(|referrer| referrer.note == "Referrer.md")
    );
    let referrer_path = referrer_stale.vault.root().join("Referrer.md");
    fs::write(&referrer_path, "external edit\n").unwrap();
    let error = commit_block_extract(
        &referrer_stale.vault,
        &referrer_stale.catalog,
        &referrer_stale.journal_dir,
        plan,
    )
    .unwrap_err();
    assert_eq!(error.code(), "stale_plan");
    assert_eq!(
        fs::read_to_string(referrer_path).unwrap(),
        "external edit\n"
    );
    assert!(!referrer_stale.vault.root().join("Extracted.md").exists());
    assert!(
        incomplete_block_moves(&referrer_stale.journal_dir)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn concurrent_extractions_to_the_same_destination_do_not_overwrite_or_lose_content() {
    let mut fixture = fixture(false);
    let reader = fixture.index.reader().unwrap();
    let make_plan = || {
        plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: String::new(),
                expected_source: fixture.source_revision.clone(),
                carry_over: Vec::new(),
            },
        )
        .unwrap()
    };
    let first_plan = make_plan();
    let second_plan = make_plan();
    assert_eq!(
        first_plan.journal.source_after_refs_hash,
        second_plan.journal.source_after_refs_hash
    );
    assert_eq!(
        first_plan.journal.source_after_remove_hash,
        second_plan.journal.source_after_remove_hash
    );
    assert_eq!(
        first_plan.journal.destination_after_hash,
        second_plan.journal.destination_after_hash
    );
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let (first, second) = std::thread::scope(|scope| {
        let first_barrier = barrier.clone();
        let first_vault = &fixture.vault;
        let first_catalog = &fixture.catalog;
        let first_journal_dir = &fixture.journal_dir;
        let first = scope.spawn(move || {
            first_barrier.wait();
            commit_block_extract(first_vault, first_catalog, first_journal_dir, first_plan)
        });
        let second_barrier = barrier.clone();
        let second_vault = &fixture.vault;
        let second_catalog = &fixture.catalog;
        let second_journal_dir = &fixture.journal_dir;
        let second = scope.spawn(move || {
            second_barrier.wait();
            commit_block_extract(
                second_vault,
                second_catalog,
                second_journal_dir,
                second_plan,
            )
        });
        (first.join().unwrap(), second.join().unwrap())
    });

    assert!(first.is_ok() || second.is_ok());
    for result in [&first, &second] {
        match result {
            Ok(_) => {}
            Err(error) => assert!(matches!(
                error,
                Error::StalePlan(_) | Error::AlreadyExists(_)
            )),
        }
    }
    let destination_after = fs::read_to_string(fixture.vault.root().join("Extracted.md")).unwrap();
    assert!(destination_after.contains("Moved text"));
    fixture
        .index
        .sync_with_catalog(&fixture.vault, &fixture.catalog)
        .unwrap();
    let reader = fixture.index.reader().unwrap();
    let recovered = recover_block_moves(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        &fixture.journal_dir,
    )
    .unwrap();
    for report in &recovered {
        assert_eq!(report.state, BlockMoveState::Completed, "{report:#?}");
        if report.sweep_pending {
            let sweep = sweep_block_move(
                &fixture.vault,
                &reader,
                &fixture.journal_dir,
                &report.move_id,
            )
            .unwrap();
            assert!(!sweep.sweep_pending);
        }
    }
    let source_after = fs::read_to_string(fixture.vault.root().join("Source.md")).unwrap();
    assert!(source_after.contains("![[Extracted]]"));
    let incomplete = incomplete_block_moves(&fixture.journal_dir).unwrap();
    assert!(
        incomplete.is_empty(),
        "{incomplete:#?}; {first:?}; {second:?}"
    );
}

#[test]
fn extract_does_not_overwrite_a_destination_created_after_planning() {
    let fixture = fixture(false);
    let reader = fixture.index.reader().unwrap();
    let plan = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: "# Extracted\n\n".into(),
            expected_source: fixture.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    let source_path = fixture.vault.root().join("Source.md");
    let source_before = fs::read(&source_path).unwrap();
    let destination_path = fixture.vault.root().join("Extracted.md");
    fs::write(&destination_path, "written by another process\n").unwrap();

    let error = commit_block_extract(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan)
        .unwrap_err();

    assert_eq!(error.code(), "already_exists");
    assert_eq!(
        fs::read(&destination_path).unwrap(),
        b"written by another process\n"
    );
    assert_eq!(fs::read(&source_path).unwrap(), source_before);
    assert!(
        incomplete_block_moves(&fixture.journal_dir)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn extract_refuses_to_plan_against_a_stale_source_index() {
    let fixture = fixture(false);
    let source_path = fixture.vault.root().join("Source.md");
    let indexed_revision = fixture.vault.read_note("Source.md").unwrap().revision;
    let mut source_text = fs::read_to_string(&source_path).unwrap();
    source_text.push_str("\nFresh text.\n");
    fs::write(&source_path, source_text).unwrap();
    let source_revision = fixture.vault.read_note("Source.md").unwrap().revision;
    let reader = fixture.index.reader().unwrap();

    let stale_source = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: "# Extracted\n\n".into(),
            expected_source: indexed_revision,
            carry_over: Vec::new(),
        },
    )
    .unwrap_err();
    assert_eq!(stale_source.code(), "stale_plan");

    let stale_index = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: "# Extracted\n\n".into(),
            expected_source: source_revision,
            carry_over: Vec::new(),
        },
    )
    .unwrap_err();

    assert_eq!(stale_index.code(), "stale_plan");
}

#[test]
fn extract_recovery_rolls_forward_after_the_create_only_commit_point() {
    let fixture = fixture(false);
    let reader = fixture.index.reader().unwrap();
    let plan = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: "# Extracted\n\n".into(),
            expected_source: fixture.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    let journal = plan.journal;
    save_journal(&fixture.journal_dir, &journal).unwrap();
    assert!(
        create_note_if_absent(
            fixture.vault.root(),
            &journal.destination,
            &journal.destination_after,
        )
        .unwrap()
    );
    assert!(!journal.destination_written);

    let reports = recover_block_moves(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        &fixture.journal_dir,
    )
    .unwrap();

    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].state, BlockMoveState::Completed);
    assert!(!reports[0].catalog_pending);
    assert!(
        fs::read_to_string(fixture.vault.root().join("Extracted.md"))
            .unwrap()
            .contains("Moved text")
    );
    assert!(
        fs::read_to_string(fixture.vault.root().join("Source.md"))
            .unwrap()
            .contains("![[Extracted]]")
    );
}

#[cfg(unix)]
#[test]
fn extract_recovery_refuses_destination_symlink_swapped_after_check_and_keeps_source() {
    use std::os::unix::fs::symlink;

    let fixture = fixture(false);
    let reader = fixture.index.reader().unwrap();
    let plan = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: "# Extracted\n\n".into(),
            expected_source: fixture.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    let journal = plan.journal;
    save_journal(&fixture.journal_dir, &journal).unwrap();

    let source_path = fixture.vault.root().join(&journal.source);
    let source_before = fs::read(&source_path).unwrap();
    let destination_path = fixture.vault.root().join(&journal.destination);
    fs::write(&destination_path, &journal.destination_after).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let matching_file = outside.path().join("Entry.md");
    fs::write(&matching_file, &journal.destination_after).unwrap();

    let error = create_only_hash_after_check(
        fixture.vault.root(),
        &journal.destination,
        journal.destination_after.len(),
        || {
            fs::remove_file(&destination_path).unwrap();
            symlink(&matching_file, &destination_path).unwrap();
        },
    )
    .unwrap_err();

    assert_eq!(error.code(), "io");
    assert_eq!(fs::read(&source_path).unwrap(), source_before);

    let reports = recover_block_moves(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        &fixture.journal_dir,
    )
    .unwrap();

    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].state, BlockMoveState::Incomplete);
    assert_eq!(fs::read(&source_path).unwrap(), source_before);
    assert!(
        fs::symlink_metadata(destination_path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[cfg(unix)]
#[test]
fn extract_recovery_refuses_destination_parent_symlink_swapped_after_check_and_keeps_source() {
    use std::os::unix::fs::symlink;

    let fixture = fixture(false);
    let reader = fixture.index.reader().unwrap();
    let plan = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Nested/Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: "# Extracted\n\n".into(),
            expected_source: fixture.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    let journal = plan.journal;
    save_journal(&fixture.journal_dir, &journal).unwrap();

    let source_path = fixture.vault.root().join(&journal.source);
    let source_before = fs::read(&source_path).unwrap();
    let destination_path = fixture.vault.root().join(&journal.destination);
    let parent_path = destination_path.parent().unwrap();
    fs::create_dir(parent_path).unwrap();
    fs::write(
        &destination_path,
        vec![b'x'; journal.destination_after.len()],
    )
    .unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(
        outside.path().join("Extracted.md"),
        &journal.destination_after,
    )
    .unwrap();

    let error = create_only_hash_after_check(
        fixture.vault.root(),
        &journal.destination,
        journal.destination_after.len(),
        || {
            fs::rename(parent_path, fixture.vault.root().join("Retained")).unwrap();
            symlink(outside.path(), parent_path).unwrap();
        },
    )
    .unwrap_err();

    assert_eq!(error.code(), "invalid_path");
    assert_eq!(fs::read(&source_path).unwrap(), source_before);

    let reports = recover_block_moves(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        &fixture.journal_dir,
    )
    .unwrap();

    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].state, BlockMoveState::Incomplete);
    assert_eq!(fs::read(&source_path).unwrap(), source_before);
    assert!(
        fs::symlink_metadata(parent_path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read(outside.path().join("Extracted.md")).unwrap(),
        journal.destination_after.as_bytes()
    );
}

#[test]
fn extract_recovery_preserves_post_commit_destination_edits() {
    let fixture = fixture(false);
    let reader = fixture.index.reader().unwrap();
    let plan = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: "# Extracted\n\n".into(),
            expected_source: fixture.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    let mut journal = plan.journal;
    journal.destination_written = true;
    journal.source_refs_written = true;
    save_journal(&fixture.journal_dir, &journal).unwrap();

    fs::write(
        fixture.vault.root().join(&journal.source),
        &journal.source_after_refs,
    )
    .unwrap();
    assert!(journal.source_after_refs.contains("[[Extracted#^block-a]]"));
    assert!(journal.source_after_refs.contains("Moved text"));
    let external_destination = format!("{}\nExternal edit.\n", journal.destination_after);
    fs::write(
        fixture.vault.root().join(&journal.destination),
        &external_destination,
    )
    .unwrap();
    assert!(destination_has_anchor(fixture.vault.root(), &journal));

    let reports = recover_block_moves(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        &fixture.journal_dir,
    )
    .unwrap();

    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].state, BlockMoveState::Incomplete);
    assert_eq!(
        fs::read_to_string(fixture.vault.root().join(&journal.destination)).unwrap(),
        external_destination
    );
    let source_after = fs::read_to_string(fixture.vault.root().join(&journal.source)).unwrap();
    assert!(source_after.contains("[[Extracted#^block-a]]"));
    assert!(source_after.contains("Moved text"));
    assert!(!source_after.contains("![[Extracted]]"));
    let incomplete = incomplete_block_moves(&fixture.journal_dir).unwrap();
    assert_eq!(incomplete.len(), 1);
    assert!(
        incomplete[0]
            .reason
            .contains("destination changed after extraction commit")
    );
    assert!(incomplete[0].pending_notes.contains(&journal.source));

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let destination = fixture.vault.root().join(&journal.destination);
        fs::remove_file(&destination).unwrap();
        symlink(fixture.vault.root().join(&journal.source), &destination).unwrap();

        let reports = recover_block_moves(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            &fixture.journal_dir,
        )
        .unwrap();

        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].state, BlockMoveState::Incomplete);
        assert!(
            fs::symlink_metadata(destination)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            incomplete_block_moves(&fixture.journal_dir).unwrap().len(),
            1
        );
    }
}

#[test]
fn extract_creates_missing_destination_folders_and_refuses_symlinks() {
    let fixture = fixture(false);
    let reader = fixture.index.reader().unwrap();
    for destination in ["Nested/../Extracted.md", "bad:stream.md", "CON.md"] {
        let invalid = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: destination.into(),
                title: "Extracted".into(),
                skeleton: "# Extracted\n\n".into(),
                expected_source: fixture.source_revision.clone(),
                carry_over: Vec::new(),
            },
        )
        .unwrap_err();
        assert_eq!(invalid.code(), "invalid_path", "{destination}");
    }
    let missing = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &reader,
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Missing/Extracted.md".into(),
            title: "Extracted".into(),
            skeleton: "# Extracted\n\n".into(),
            expected_source: fixture.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), fixture.vault.root().join("Linked")).unwrap();
        let linked = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Linked/Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: "# Extracted\n\n".into(),
                expected_source: fixture.source_revision.clone(),
                carry_over: Vec::new(),
            },
        )
        .unwrap_err();
        assert_eq!(linked.code(), "invalid_path");
    }
    let report = commit_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &fixture.journal_dir,
        missing,
    )
    .unwrap();
    assert_eq!(report.state, BlockMoveState::Completed);
    assert!(fixture.vault.root().join("Missing/Extracted.md").is_file());
}

#[test]
fn extract_destination_create_only_write_reports_an_existing_note_as_not_created() {
    let root = tempfile::tempdir().unwrap();
    assert!(create_note_if_absent(root.path(), "New/Entry.md", "Alpha\n").unwrap());

    assert!(!create_note_if_absent(root.path(), "New/Entry.md", "Bravo\n").unwrap());
    let written = fs::read_to_string(root.path().join("New/Entry.md")).unwrap();
    assert_eq!(written, "Alpha\n");
}

#[test]
fn extract_destination_create_only_write_is_atomic_between_competitors() {
    let root = tempfile::tempdir().unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
    let workers = ["Alpha\n", "Bravo\n"].map(|content| {
        let root = root.path().to_path_buf();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            create_note_if_absent(&root, "New/Entry.md", content).unwrap()
        })
    });
    barrier.wait();
    let results = workers.map(|worker| worker.join().unwrap());

    assert_eq!(results.into_iter().filter(|created| *created).count(), 1);
    let written = fs::read_to_string(root.path().join("New/Entry.md")).unwrap();
    assert!(matches!(written.as_str(), "Alpha\n" | "Bravo\n"));
}

#[cfg(unix)]
#[test]
fn extract_create_only_link_uses_validated_parent_handle_after_symlink_swap() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let destination = "Nested/Entry.md";
    create_parent_directories(root.path(), destination).unwrap();
    let parent = root.path().join("Nested");
    let parent_handle = open_note_parent(root.path(), destination).unwrap();
    let temporary_name = std::ffi::OsStr::new(".extract.tmp");
    let temporary = parent.join(temporary_name);
    let mut temporary_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .unwrap();
    temporary_file.write_all(b"entry\n").unwrap();

    fs::rename(&parent, root.path().join("Retained")).unwrap();
    symlink(outside.path(), &parent).unwrap();

    let error = link_note_if_absent(
        &parent_handle,
        root.path(),
        destination,
        temporary_name,
        &temporary_file,
    )
    .unwrap_err();

    assert_eq!(error.code(), "invalid_path");
    assert!(!outside.path().join("Entry.md").exists());
    assert!(!root.path().join("Retained/Entry.md").exists());
    assert!(root.path().join("Retained/.extract.tmp").exists());
}

#[test]
fn move_rewrites_in_vault_links_and_transitions_block_identity() {
    let mut fixture = fixture(true);
    let plan = fixture
        .plan(
            &fixture.source,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap();
    assert!(
        plan.summary
            .referrers
            .iter()
            .any(|referrer| referrer.note == "Referrer.md")
    );
    let anchor = plan.summary.anchor.clone();
    let report =
        commit_block_move(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan).unwrap();
    assert_eq!(report.state, BlockMoveState::Completed);
    assert!(report.sweep_pending);
    assert!(!report.catalog_pending);
    assert_eq!(report.anchor, "block-a");
    for note in &report.rewritten_notes {
        let on_disk = fs::read(fixture.vault.root().join(note)).unwrap();
        assert_eq!(
            report.written_hashes.get(note),
            Some(&blake3::hash(&on_disk).to_hex().to_string()),
            "{note}: the report names the hash the move wrote"
        );
    }

    let source = fs::read_to_string(fixture.vault.root().join("Source.md")).unwrap();
    let destination = fs::read_to_string(fixture.vault.root().join("Destination.md")).unwrap();
    let referrer = fs::read_to_string(fixture.vault.root().join("Referrer.md")).unwrap();
    assert!(!source.contains("Moved text"));
    assert!(source.contains("[[Destination#^block-a]]"));
    assert!(destination.contains("Moved text with [[Destination#^block-a]] ^block-a"));
    assert!(destination.contains("[[Destination#^block-a|old]]"));
    assert!(referrer.contains("[[Destination#^block-a|alias]]"));
    assert!(referrer.contains("![[Destination#^block-a]]"));

    let destination_text = fs::read_to_string(fixture.vault.root().join("Destination.md")).unwrap();
    let analysis = analyze(&destination_text);
    let fingerprints =
        crate::metadata::block_fingerprints("Destination.md", &destination_text, &analysis);
    let ordinal = analysis
        .blocks
        .iter()
        .position(|block| block.anchor.as_deref() == Some(anchor.as_str()))
        .unwrap();
    let moved_id = fixture
        .catalog
        .identity_for(&fingerprints[ordinal])
        .unwrap()
        .unwrap();
    assert_eq!(
        fixture.catalog.resolve_identity(&moved_id).unwrap(),
        fixture
            .catalog
            .resolve_identity(&fixture.source.block_id)
            .unwrap()
    );
    let fresh_vault = Vault::open(fixture.vault.root()).unwrap();
    fixture
        .index
        .sync_with_catalog(&fresh_vault, &fixture.catalog)
        .unwrap();
    let reader = fixture.index.reader().unwrap();
    let report =
        sweep_block_move(&fresh_vault, &reader, &fixture.journal_dir, &report.move_id).unwrap();
    assert!(!report.sweep_pending);
    assert!(
        incomplete_block_moves(&fixture.journal_dir)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn move_rewrites_block_links_in_tables_and_around_parentheses() {
    let mut fixture = fixture(false);
    let table = "| a |\n|---|\n| [[Source#^block-a\\|alias]] |\n\n\
                 [x](Source.md#^block-a \"a](b\") [![i](pic.png)](Source.md#^block-a)\n";
    fs::write(fixture.vault.root().join("Table.md"), table).unwrap();
    fixture.vault = Vault::open(fixture.vault.root()).unwrap();
    fixture
        .index
        .sync_with_catalog(&fixture.vault, &fixture.catalog)
        .unwrap();
    let plan = fixture
        .plan(
            &fixture.source,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap();
    commit_block_move(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan).unwrap();
    assert_eq!(
        fs::read_to_string(fixture.vault.root().join("Table.md")).unwrap(),
        "| a |\n|---|\n| [[Destination#^block-a\\|alias]] |\n\n\
         [x](Destination.md#^block-a \"a](b\") [![i](pic.png)](Destination.md#^block-a)\n"
    );
}

#[test]
fn move_makes_generated_block_portable_with_deterministic_anchor() {
    let mut fixture = fixture(false);
    let source_path = fixture.vault.root().join("Source.md");
    fs::write(&source_path, "Before.\n\nMoved text with café.\n").unwrap();
    let vault = Vault::open(fixture.vault.root()).unwrap();
    let source_file = vault.read_note("Source.md").unwrap();
    let source_text = source_file.text().unwrap();
    let analysis = analyze(source_text);
    let fingerprints = crate::metadata::block_fingerprints("Source.md", source_text, &analysis);
    let ordinal = analysis
        .blocks
        .iter()
        .position(|block| {
            block.kind == "paragraph"
                && source_text[block.byte_start as usize..block.byte_end as usize].contains("café")
        })
        .unwrap();
    let id = fixture
        .catalog
        .mint_identity(&fingerprints[ordinal])
        .unwrap();
    fixture
        .index
        .sync_with_catalog(&vault, &fixture.catalog)
        .unwrap();
    let source = BlockRef {
        note: "Source.md".into(),
        block_id: id.clone(),
    };
    let plan = fixture
        .plan(
            &source,
            destination(),
            &source_file.revision,
            &fixture.destination_revision,
        )
        .unwrap();
    assert!(plan.summary.will_make_portable);
    let anchor = plan.summary.anchor.clone();
    assert_eq!(anchor.len(), 8);
    assert!(
        anchor
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ('2'..='7').contains(&ch))
    );
    let report = commit_block_move(&vault, &fixture.catalog, &fixture.journal_dir, plan).unwrap();
    assert_eq!(report.state, BlockMoveState::Completed);
    let moved = fs::read_to_string(fixture.vault.root().join("Destination.md")).unwrap();
    assert!(moved.contains(&format!("Moved text with café. ^{anchor}")));
    assert!(
        !fs::read_to_string(source_path)
            .unwrap()
            .contains("Moved text")
    );
}

#[test]
fn stale_referrer_rejects_move_before_destination_commit() {
    let fixture = fixture(true);
    let plan = fixture
        .plan(
            &fixture.source,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap();
    fs::write(
        fixture.vault.root().join("Referrer.md"),
        "Changed after planning.\n",
    )
    .unwrap();
    let refused = commit_block_move(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan)
        .unwrap_err();
    assert_eq!(refused.code(), "stale_plan");
    assert_eq!(
        fs::read_to_string(fixture.vault.root().join("Destination.md")).unwrap(),
        "Destination note.\n\nSee [[Source#^block-a|old]].\n"
    );
    assert!(
        fs::read_to_string(fixture.vault.root().join("Source.md"))
            .unwrap()
            .contains("Moved text")
    );
    assert!(
        incomplete_block_moves(&fixture.journal_dir)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn planning_refusals_have_codes_the_ui_can_act_on() {
    let fixture = fixture(false);
    let stale = Revision {
        hash: "not-the-current-hash".into(),
        ..fixture.source_revision.clone()
    };
    let error = fixture
        .plan(
            &fixture.source,
            destination(),
            &stale,
            &fixture.destination_revision,
        )
        .unwrap_err();
    assert_eq!(error.code(), "stale_plan");

    let gone = BlockRef {
        note: "Source.md".into(),
        block_id: "no-such-block".into(),
    };
    let error = fixture
        .plan(
            &gone,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap_err();
    assert_eq!(error.code(), "block_gone");
}

#[test]
fn catalog_warning_does_not_turn_a_finished_markdown_move_incomplete() {
    let fixture = fixture(false);
    let plan = fixture
        .plan(
            &fixture.source,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap();
    let mut journal = plan.journal;
    journal.destination_written = true;
    journal.source_removed = true;
    journal.identity_transitioned = false;
    journal.identity_error = None;
    journal.sweep_pending = false;

    let report = report_for(&fixture.vault, &journal);
    assert_eq!(report.state, BlockMoveState::Completed);
    assert!(report.catalog_pending);
    assert!(report.identity_error.is_none());
    save_journal(&fixture.journal_dir, &journal).unwrap();
    let incomplete = incomplete_block_moves(&fixture.journal_dir).unwrap();
    assert_eq!(incomplete.len(), 1);
    assert_eq!(incomplete[0].move_id, journal.move_id);
    assert_eq!(incomplete[0].pending_notes, [journal.destination]);
    assert_eq!(
        incomplete[0].reason,
        "catalog identity transition is pending"
    );
}

#[test]
fn a_moved_list_item_carries_its_anchor_on_its_own_line_not_its_childs() {
    let source = "- item\n  - nested\n- other\n";
    let analysis = analyze(source);
    let block = analysis
        .blocks
        .iter()
        .find(|block| block.kind == "list_item")
        .unwrap();
    let span = block_span(source, block, true).unwrap();
    assert_eq!(
        block_fragment(source, span, &analysis, block, "id", "\n").unwrap(),
        "- item ^id\n  - nested"
    );
}

#[test]
fn notes_that_never_mention_the_anchor_are_not_parsed_for_links() {
    assert!(mentions_anchor("See [[Src#^Block-A]].", "block-a"));
    assert!(!mentions_anchor("See [[Src#^other]].", "block-a"));
    assert!(!mentions_anchor("anything", ""));
}

#[test]
fn newly_created_referrer_is_rewritten_by_the_post_commit_sweep() {
    let mut fixture = fixture(false);
    let plan = fixture
        .plan(
            &fixture.source,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap();
    fs::write(
        fixture.vault.root().join("NewReferrer.md"),
        "[[Source#^block-a]]\n",
    )
    .unwrap();
    let report =
        commit_block_move(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan).unwrap();
    let fresh_vault = Vault::open(fixture.vault.root()).unwrap();
    fixture
        .index
        .sync_with_catalog(&fresh_vault, &fixture.catalog)
        .unwrap();
    let reader = fixture.index.reader().unwrap();
    let mut report =
        sweep_block_move(&fresh_vault, &reader, &fixture.journal_dir, &report.move_id).unwrap();
    assert_eq!(report.state, BlockMoveState::Completed);
    assert!(report.sweep_pending);
    assert!(
        fs::read_to_string(fixture.vault.root().join("NewReferrer.md"))
            .unwrap()
            .contains("[[Destination#^block-a]]")
    );
    let indexed_vault = Vault::open(fixture.vault.root()).unwrap();
    fixture
        .index
        .sync_with_catalog(&indexed_vault, &fixture.catalog)
        .unwrap();
    let indexed_reader = fixture.index.reader().unwrap();
    report = sweep_block_move(
        &indexed_vault,
        &indexed_reader,
        &fixture.journal_dir,
        &report.move_id,
    )
    .unwrap();
    assert!(!report.sweep_pending);
    assert!(
        incomplete_block_moves(&fixture.journal_dir)
            .unwrap()
            .is_empty()
    );
}

/// A journal whose destination write happened and nothing after it did.
fn committed_destination(fixture: &Fixture) -> MoveJournal {
    let mut journal = fixture
        .plan(
            &fixture.source,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap()
        .journal;
    fs::write(
        fixture.vault.root().join("Destination.md"),
        &journal.destination_after,
    )
    .unwrap();
    journal.destination_written = true;
    save_journal(&fixture.journal_dir, &journal).unwrap();
    journal
}

fn recover(fixture: &Fixture) -> Vec<BlockMoveReport> {
    let vault = Vault::open(fixture.vault.root()).unwrap();
    let reader = fixture.index.reader().unwrap();
    recover_block_moves(&vault, &fixture.catalog, &reader, &fixture.journal_dir).unwrap()
}

fn finish(fixture: &Fixture, id: &str, confirmed: &[(&str, &str)]) -> BlockMoveFinish {
    let vault = Vault::open(fixture.vault.root()).unwrap();
    let reader = fixture.index.reader().unwrap();
    let confirmed = confirmed
        .iter()
        .map(|(note, hash)| (note.to_string(), hash.to_string()))
        .collect();
    finish_block_move_with_save_lock(
        &vault,
        &reader,
        &fixture.catalog,
        &fixture.journal_dir,
        id,
        &confirmed,
        None,
    )
    .unwrap()
}

fn note(fixture: &Fixture, name: &str) -> String {
    fs::read_to_string(fixture.vault.root().join(name)).unwrap()
}

#[test]
fn dismiss_before_the_commit_point_drops_only_the_journal() {
    let fixture = fixture(true);
    let journal = fixture
        .plan(
            &fixture.source,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap()
        .journal;
    save_journal(&fixture.journal_dir, &journal).unwrap();
    let before = ["Source.md", "Destination.md", "Referrer.md"].map(|n| note(&fixture, n));

    dismiss_block_move(
        &fixture.vault,
        &fixture.catalog,
        &fixture.journal_dir,
        &journal.move_id,
    )
    .unwrap();

    assert!(
        incomplete_block_moves(&fixture.journal_dir)
            .unwrap()
            .is_empty()
    );
    let after = ["Source.md", "Destination.md", "Referrer.md"].map(|n| note(&fixture, n));
    assert_eq!(after, before);
    assert_eq!(
        fixture
            .catalog
            .identity_for(&journal.source_fingerprint)
            .unwrap()
            .as_deref(),
        Some(fixture.source.block_id.as_str())
    );
}

#[test]
fn dismiss_after_the_commit_point_keeps_both_copies_and_moves_the_identity() {
    let mut fixture = fixture(true);
    let journal = committed_destination(&fixture);
    // The destination copy was indexed on its own before the person dismissed the move.
    let vault = Vault::open(fixture.vault.root()).unwrap();
    fixture
        .index
        .sync_with_catalog(&vault, &fixture.catalog)
        .unwrap();
    let before = ["Source.md", "Destination.md", "Referrer.md"].map(|n| note(&fixture, n));
    // Harder still: something minted the destination copy its own identity meanwhile.
    let destination = fs::read_to_string(vault.root().join(&journal.destination)).unwrap();
    let moved = moved_fingerprints(&fixture.catalog, &journal, &destination).unwrap();
    fixture.catalog.mint_identity(&moved[0].2).unwrap();

    dismiss_block_move(
        &vault,
        &fixture.catalog,
        &fixture.journal_dir,
        &journal.move_id,
    )
    .unwrap();

    let after = ["Source.md", "Destination.md", "Referrer.md"].map(|n| note(&fixture, n));
    assert_eq!(after, before, "no text is written or deleted");
    assert!(recover(&fixture).is_empty(), "the journal is gone");
    let id = fixture.source.block_id.as_str();
    assert_ne!(
        fixture
            .catalog
            .identity_for(&journal.source_fingerprint)
            .unwrap()
            .as_deref(),
        Some(id),
        "the source copy no longer holds the moved identity"
    );
    fixture
        .index
        .sync_with_catalog(&vault, &fixture.catalog)
        .unwrap();
    let location = fixture
        .index
        .reader()
        .unwrap()
        .block_location(id)
        .unwrap()
        .unwrap();
    assert_eq!(location.path, "Destination.md");
}

#[test]
fn finish_writes_nothing_until_a_changed_revision_is_confirmed() {
    let fixture = fixture(true);
    let journal = committed_destination(&fixture);
    let edited = "Edited since. [[Source#^block-a|alias]]\n";
    fs::write(fixture.vault.root().join("Referrer.md"), edited).unwrap();
    let source = note(&fixture, "Source.md");

    let BlockMoveFinish::Changed { notes } = finish(&fixture, &journal.move_id, &[]) else {
        panic!("a changed referrer must be confirmed");
    };
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].note, "Referrer.md");
    assert_eq!(note(&fixture, "Source.md"), source);
    assert_eq!(note(&fixture, "Referrer.md"), edited);
    // A confirmation of some other revision does not count.
    assert!(matches!(
        finish(&fixture, &journal.move_id, &[("Referrer.md", "stale")]),
        BlockMoveFinish::Changed { .. }
    ));

    let BlockMoveFinish::Finished { report } = finish(
        &fixture,
        &journal.move_id,
        &[("Referrer.md", &notes[0].hash)],
    ) else {
        panic!("the confirmed revision lets the move finish");
    };
    assert_eq!(report.state, BlockMoveState::Completed);
    assert!(!note(&fixture, "Source.md").contains("Moved text"));
    assert!(note(&fixture, "Referrer.md").contains("Destination"));
    assert!(note(&fixture, "Referrer.md").starts_with("Edited since."));
}

#[test]
fn recovery_reports_an_unreadable_referrer_and_finishes_the_rest() {
    let fixture = fixture(true);
    committed_destination(&fixture);
    let referrer = fixture.vault.root().join("Referrer.md");
    fs::write(&referrer, b"[[Source#^block-a]] \xff\n").unwrap();

    let reports = recover(&fixture);
    assert_eq!(reports[0].state, BlockMoveState::Incomplete);
    assert_eq!(reports[0].pending_notes, ["Referrer.md"]);
    assert!(reports[0].skipped_referrers[0].reason.contains("UTF-8"));
    assert_eq!(fs::read(&referrer).unwrap(), b"[[Source#^block-a]] \xff\n");
    let source = fs::read_to_string(fixture.vault.root().join("Source.md")).unwrap();
    assert!(!source.contains("Moved text"));

    fs::write(&referrer, "[[Source#^block-a]]\n").unwrap();
    assert_eq!(recover(&fixture)[0].state, BlockMoveState::Completed);
    assert_eq!(
        fs::read_to_string(&referrer).unwrap(),
        "[[Destination#^block-a]]\n"
    );
}

#[test]
fn recovery_keeps_the_journal_when_the_source_cannot_be_read() {
    let fixture = fixture(false);
    let journal = committed_destination(&fixture);
    let source = fixture.vault.root().join("Source.md");
    fs::write(&source, b"Moved text ^block-a \xff\n").unwrap();

    let reports = recover(&fixture);
    assert_eq!(reports[0].state, BlockMoveState::Incomplete);
    assert_eq!(fs::read(&source).unwrap(), b"Moved text ^block-a \xff\n");
    assert!(journal_path(&fixture.journal_dir, &journal.move_id).exists());
}

#[test]
fn recovery_never_removes_a_block_edited_after_the_commit() {
    let fixture = fixture(false);
    committed_destination(&fixture);
    let source = fixture.vault.root().join("Source.md");
    let edited = "Before.\n\nMoved text, now longer ^block-a\n\nSee [[Source#^block-a]].\n";
    fs::write(&source, edited).unwrap();

    let reports = recover(&fixture);
    assert_eq!(reports[0].state, BlockMoveState::Incomplete);
    assert_eq!(fs::read_to_string(&source).unwrap(), edited);

    // Deleting the leftover block is how a person settles it.
    fs::write(&source, "Before.\n\nSee [[Source#^block-a]].\n").unwrap();
    assert_eq!(recover(&fixture)[0].state, BlockMoveState::Completed);
}

#[test]
fn recovery_reports_an_edited_unanchored_block_instead_of_completing() {
    let mut fixture = fixture(false);
    let source = fixture.vault.root().join("Source.md");
    fs::write(&source, "Before.\n\nPlain text.\n").unwrap();
    fixture.vault = Vault::open(fixture.vault.root()).unwrap();
    let file = fixture.vault.read_note("Source.md").unwrap();
    let text = file.text().unwrap();
    let fingerprints = crate::metadata::block_fingerprints("Source.md", text, &analyze(text));
    fixture.source.block_id = fixture.catalog.mint_identity(&fingerprints[1]).unwrap();
    fixture.source_revision = file.revision;
    fixture
        .index
        .sync_with_catalog(&fixture.vault, &fixture.catalog)
        .unwrap();
    committed_destination(&fixture);
    let edited = "Before.\n\nPlain text, now longer.\n";
    fs::write(&source, edited).unwrap();

    let reports = recover(&fixture);
    assert_eq!(reports[0].state, BlockMoveState::Incomplete);
    assert_eq!(fs::read_to_string(&source).unwrap(), edited);

    fs::write(&source, "Before.\n").unwrap();
    assert_eq!(recover(&fixture)[0].state, BlockMoveState::Completed);
}

#[test]
fn recovery_still_removes_an_untouched_block_after_edits_elsewhere() {
    let fixture = fixture(false);
    committed_destination(&fixture);
    let source = fixture.vault.root().join("Source.md");
    fs::write(
        &source,
        "Changed.\n\nMoved text with [[#^block-a]] ^block-a\n\nAdded.\n",
    )
    .unwrap();

    assert_eq!(recover(&fixture)[0].state, BlockMoveState::Completed);
    assert_eq!(fs::read_to_string(&source).unwrap(), "Changed.\n\nAdded.\n");
}

#[test]
fn moving_a_block_takes_its_anchored_children_identities_and_links() {
    let mut fixture = fixture(false);
    let root = fixture.vault.root().to_path_buf();
    let text = "Before.\n\n- parent\n  - child ^child-a\n  - plain\n\nSee [[#^child-a]].\n";
    fs::write(root.join("Source.md"), text).unwrap();
    fs::write(root.join("Referrer.md"), "[[Source#^child-a]]\n").unwrap();
    fixture.vault = Vault::open(&root).unwrap();
    let analysis = analyze(text);
    let fingerprints = crate::metadata::block_fingerprints("Source.md", text, &analysis);
    let starting = |prefix: &str| {
        analysis
            .blocks
            .iter()
            .position(|block| {
                block.kind == "list_item" && text[block.byte_start as usize..].starts_with(prefix)
            })
            .unwrap()
    };
    let mint = |prefix| {
        fixture
            .catalog
            .mint_identity(&fingerprints[starting(prefix)])
            .unwrap()
    };
    let (parent, child, plain) = (mint("- parent"), mint("- child"), mint("- plain"));
    fixture.source.block_id = parent;
    fixture.source_revision = fixture.vault.read_note("Source.md").unwrap().revision;
    fixture
        .index
        .sync_with_catalog(&fixture.vault, &fixture.catalog)
        .unwrap();
    let plan = fixture
        .plan(
            &fixture.source,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap();
    assert!(
        plan.summary
            .referrers
            .iter()
            .any(|referrer| referrer.note == "Referrer.md")
    );

    let report =
        commit_block_move(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan).unwrap();
    assert_eq!(report.state, BlockMoveState::Completed);
    assert!(!report.catalog_pending);
    assert!(report.sweep_pending);
    assert_eq!(
        fs::read_to_string(root.join("Referrer.md")).unwrap(),
        "[[Destination#^child-a]]\n"
    );
    let source = fs::read_to_string(root.join("Source.md")).unwrap();
    assert!(source.contains("[[Destination#^child-a]]"), "{source}");

    let moved = fs::read_to_string(root.join("Destination.md")).unwrap();
    let analysis = analyze(&moved);
    let fingerprints = crate::metadata::block_fingerprints("Destination.md", &moved, &analysis);
    let ids = fixture
        .catalog
        .identities_or_provisional(&fingerprints, &moved)
        .unwrap();
    for (prefix, id) in [("- child", child), ("- plain", plain)] {
        let ordinal = analysis
            .blocks
            .iter()
            .position(|block| {
                block.kind == "list_item" && moved[block.byte_start as usize..].starts_with(prefix)
            })
            .unwrap();
        assert_eq!(
            fixture.catalog.resolve_identity(&ids[ordinal]).unwrap(),
            id,
            "{prefix}"
        );
    }
}

#[test]
fn resume_replans_changed_referrer_after_destination_commit() {
    let mut fixture = fixture(true);
    let plan = fixture
        .plan(
            &fixture.source,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap();
    let mut journal = plan.journal;
    fs::write(
        fixture.vault.root().join("Destination.md"),
        &journal.destination_after,
    )
    .unwrap();
    journal.destination_written = true;
    save_journal(&fixture.journal_dir, &journal).unwrap();
    fs::write(
        fixture.vault.root().join("Referrer.md"),
        "A newer paragraph.\n\n[[Source#^block-a|alias]]\n",
    )
    .unwrap();

    let fresh_vault = Vault::open(fixture.vault.root()).unwrap();
    fixture
        .index
        .sync_with_catalog(&fresh_vault, &fixture.catalog)
        .unwrap();
    let reader = fixture.index.reader().unwrap();

    let mut report = resume_block_move(
        &fresh_vault,
        &reader,
        &fixture.catalog,
        &fixture.journal_dir,
        &journal.move_id,
    )
    .unwrap();
    assert_eq!(report.state, BlockMoveState::Completed);
    assert!(report.sweep_pending);
    let referrer = fs::read_to_string(fixture.vault.root().join("Referrer.md")).unwrap();
    assert!(referrer.contains("A newer paragraph."));
    assert!(referrer.contains("[[Destination#^block-a|alias]]"));
    assert!(!referrer.contains("[[Source#^block-a"));
    let post_resume_vault = Vault::open(fixture.vault.root()).unwrap();
    fixture
        .index
        .sync_with_catalog(&post_resume_vault, &fixture.catalog)
        .unwrap();
    let post_resume_reader = fixture.index.reader().unwrap();
    report = sweep_block_move(
        &post_resume_vault,
        &post_resume_reader,
        &fixture.journal_dir,
        &journal.move_id,
    )
    .unwrap();
    assert!(!report.sweep_pending);
    assert!(
        !fixture
            .journal_dir
            .join(format!("{JOURNAL_PREFIX}{}.json", journal.move_id))
            .exists()
    );
}

/// The usual fixture with the moved block nested between a parent and a sibling.
fn nested_fixture() -> Fixture {
    fixture_with_source("- parent\n\t- child ^block-a\n\t- sibling\n")
}

/// `Source.md` with this text. The block to move is the one with the anchor `block-a`.
fn fixture_with_source(source: &str) -> Fixture {
    let mut fixture = fixture(false);
    fs::write(fixture.vault.root().join("Source.md"), source).unwrap();
    fixture.vault = Vault::open(fixture.vault.root()).unwrap();
    let file = fixture.vault.read_note("Source.md").unwrap();
    let text = file.text().unwrap();
    let analysis = analyze(text);
    let ordinal = analysis
        .blocks
        .iter()
        .position(|block| block.anchor.as_deref() == Some("block-a"))
        .unwrap();
    let fingerprints = crate::metadata::block_fingerprints("Source.md", text, &analysis);
    fixture.source.block_id = fixture
        .catalog
        .mint_identity(&fingerprints[ordinal])
        .unwrap();
    fixture.source_revision = file.revision;
    fixture
        .index
        .sync_with_catalog(&fixture.vault, &fixture.catalog)
        .unwrap();
    fixture
}

/// A journal as an earlier version planned it: the block cut from its marker, so its
/// indentation ran into the sibling's.
fn earlier_journal(fixture: &Fixture) -> MoveJournal {
    let mut journal = fixture
        .plan(
            &fixture.source,
            destination(),
            &fixture.source_revision,
            &fixture.destination_revision,
        )
        .unwrap()
        .journal;
    journal.structure_checked = false;
    journal.source_after_remove = "- parent\n\t\t- sibling\n".into();
    journal.source_after_remove_hash = hash(&journal.source_after_remove);
    save_journal(&fixture.journal_dir, &journal).unwrap();
    journal
}

#[test]
fn recovery_cuts_a_nested_block_with_its_indentation() {
    let fixture = nested_fixture();
    committed_destination(&fixture);
    let source = fixture.vault.root().join("Source.md");
    fs::write(
        &source,
        "- parent\n\t- child ^block-a\n\t- sibling\n\nAdded.\n",
    )
    .unwrap();

    assert_eq!(recover(&fixture)[0].state, BlockMoveState::Completed);
    assert_eq!(
        fs::read_to_string(&source).unwrap(),
        "- parent\n\t- sibling\n\nAdded.\n"
    );
}

#[test]
fn recovery_replans_the_removal_an_earlier_version_planned() {
    let fixture = nested_fixture();
    let journal = earlier_journal(&fixture);
    // Written, then interrupted before the journal said so.
    fs::write(
        fixture.vault.root().join("Destination.md"),
        &journal.destination_after,
    )
    .unwrap();

    assert_eq!(recover(&fixture)[0].state, BlockMoveState::Completed);
    assert_eq!(note(&fixture, "Source.md"), "- parent\n\t- sibling\n");
}

#[test]
fn recovery_drops_an_unwritten_plan_from_an_earlier_version() {
    let fixture = nested_fixture();
    let journal = earlier_journal(&fixture);
    let source = note(&fixture, "Source.md");
    let destination = note(&fixture, "Destination.md");

    assert!(recover(&fixture).is_empty());
    assert_eq!(note(&fixture, "Source.md"), source);
    assert_eq!(note(&fixture, "Destination.md"), destination);
    assert!(!journal_path(&fixture.journal_dir, &journal.move_id).exists());
}

#[test]
fn recovery_leaves_a_block_whose_removal_would_now_change_others() {
    let fixture = nested_fixture();
    committed_destination(&fixture);
    let source = fixture.vault.root().join("Source.md");
    // Without the item, "---" would turn the paragraph above into a heading.
    let edited = "Para\n- child ^block-a\n---\n";
    fs::write(&source, edited).unwrap();

    assert_eq!(recover(&fixture)[0].state, BlockMoveState::Incomplete);
    assert_eq!(fs::read_to_string(&source).unwrap(), edited);
}

#[test]
fn recovery_keeps_the_source_of_an_extraction_an_earlier_version_planned() {
    let fixture = nested_fixture();
    let mut plan = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &fixture.index.reader().unwrap(),
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Fresh.md".into(),
            title: "Fresh".into(),
            skeleton: String::new(),
            expected_source: fixture.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    plan.journal.structure_checked = false;
    plan.journal.source_after_remove = "- parent\n\t![[Fresh]]\t- sibling\n".into();
    plan.journal.source_after_remove_hash = hash(&plan.journal.source_after_remove);
    save_journal(&fixture.journal_dir, &plan.journal).unwrap();
    // Written, then interrupted before the journal said so.
    fs::write(
        fixture.vault.root().join("Fresh.md"),
        &plan.journal.destination_after,
    )
    .unwrap();
    let source = note(&fixture, "Source.md");

    let report = &recover(&fixture)[0];
    assert_eq!(report.state, BlockMoveState::Incomplete);
    assert!(
        report.skipped_referrers[0]
            .reason
            .contains("earlier version"),
        "{report:?}"
    );
    assert_eq!(note(&fixture, "Source.md"), source);
}

#[test]
fn an_extraction_into_a_constructor_that_leaves_a_fence_open_is_refused() {
    let fixture = nested_fixture();
    let source = note(&fixture, "Source.md");
    let error = plan_block_extract(
        &fixture.vault,
        &fixture.catalog,
        &fixture.index.reader().unwrap(),
        BlockExtractRequest {
            source: fixture.source.clone(),
            destination: "Fresh.md".into(),
            title: "Fresh".into(),
            skeleton: "```\nopen\n".into(),
            expected_source: fixture.source_revision.clone(),
            carry_over: Vec::new(),
        },
    )
    .unwrap_err();

    assert!(matches!(error, Error::UnsafePatch(_)), "{error:?}");
    assert_eq!(note(&fixture, "Source.md"), source);
    assert!(!fixture.vault.root().join("Fresh.md").exists());
}

/// A link to the anchor would find the template's block instead of the extracted one.
#[test]
fn an_extraction_into_a_template_that_has_the_anchor_is_refused() {
    let plan = |source: &str, skeleton: &str| {
        let fixture = fixture_with_source(source);
        plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &fixture.index.reader().unwrap(),
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Fresh.md".into(),
                title: "Fresh".into(),
                skeleton: skeleton.into(),
                expected_source: fixture.source_revision.clone(),
                carry_over: Vec::new(),
            },
        )
        .map(|plan| plan.journal.destination_after)
    };
    let heading = "## Part ^block-a\n\nUnder it.\n";
    for source in [heading, "Text. ^block-a\n"] {
        let result = plan(source, "From the template. ^block-a\n");
        assert!(
            matches!(result, Err(Error::DuplicateAnchor(_))),
            "{source}: {result:?}"
        );
    }

    // The title heading stands for the extracted heading, so there the anchor is the same one.
    let after = plan(heading, "# Fresh ^block-a\n").unwrap();
    assert_eq!(after.matches("^block-a").count(), 1, "{after}");
}

/// A block that has never been moved is named by a provisional handle over the note's
/// text, so rewriting the note's own links must not lose the block (REQ-PAT-09).
#[test]
fn extraction_plans_when_the_source_note_links_to_what_moves() {
    for (source_text, kind, line, expected) in [
        (
            "# Alpha\n\n## Part one\n\ntext\n\n## Part two\n\nend [[#Part one]]\n",
            "heading",
            3,
            "end [[Gamma#Gamma]]",
        ),
        (
            "# Alpha\n\n## Part one\n\ntext\n\n## Part two\n\nend [[Alpha#Part one]]\n",
            "heading",
            3,
            "end [[Gamma#Gamma]]",
        ),
        (
            "# Alpha\n\n- one\n- two ^two1\n  - kid ^x1\n- three\n\nsee [[#^two1]]\n",
            "list_item",
            4,
            "see [[Gamma#^two1]]",
        ),
        (
            "see [[#^two1]] and [[#^two1|again]]\r\n\r\ntwo ^two1\r\n\r\nlast\r\n",
            "paragraph",
            3,
            "see [[Gamma#^two1]] and [[Gamma#^two1|again]]\r\n\r\n![[Gamma]]\r\n\r\nlast\r\n",
        ),
    ] {
        let vault_dir = tempfile::tempdir().unwrap();
        let local_dir = tempfile::tempdir().unwrap();
        fs::write(vault_dir.path().join("Alpha.md"), source_text).unwrap();
        let vault = Vault::open(vault_dir.path()).unwrap();
        let catalog = Catalog::open(
            vault_dir.path(),
            &local_dir.path().join("catalog-device.json"),
        )
        .unwrap();
        let source_file = vault.read_note("Alpha.md").unwrap();
        let analysis = analyze(source_text);
        let fingerprints = catalog.fingerprints("Alpha.md", source_text, &analysis);
        let ids = catalog
            .identities_or_provisional(&fingerprints, source_text)
            .unwrap();
        let ordinal = analysis
            .blocks
            .iter()
            .position(|block| block.kind == kind && block.line_start == line)
            .unwrap();
        let (mut index, _) =
            crate::index::Index::open(&local_dir.path().join("index.sqlite")).unwrap();
        index.sync_with_catalog(&vault, &catalog).unwrap();

        let plan = plan_block_extract(
            &vault,
            &catalog,
            &index.reader().unwrap(),
            BlockExtractRequest {
                source: BlockRef {
                    note: "Alpha.md".into(),
                    block_id: ids[ordinal].clone(),
                },
                destination: "Gamma.md".into(),
                title: "Gamma".into(),
                skeleton: String::new(),
                expected_source: source_file.revision,
                carry_over: Vec::new(),
            },
        )
        .unwrap_or_else(|error| panic!("{source_text:?}: {error}"));
        let report = commit_block_extract(
            &vault,
            &catalog,
            &local_dir.path().join("move-journals"),
            plan,
        )
        .unwrap();

        assert_eq!(report.state, BlockMoveState::Completed, "{source_text:?}");
        let after = fs::read_to_string(vault_dir.path().join("Alpha.md")).unwrap();
        assert!(after.contains(expected), "{source_text:?} became {after:?}");
        assert!(after.contains("![[Gamma]]"), "{after:?}");
    }
}

/// A heading link may name a heading by any tail of its path, as following it does.
#[test]
fn extraction_repairs_a_heading_link_that_names_part_of_the_path() {
    let vault_dir = tempfile::tempdir().unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let source_text = "# Alpha\n\n## Part one\n\ntext\n\n### Sub\n\nmore\n";
    fs::write(vault_dir.path().join("Alpha.md"), source_text).unwrap();
    fs::write(
        vault_dir.path().join("Refs.md"),
        "[[Alpha#Part one#Sub]] [[Alpha#part ONE#sub|x]] [[Alpha#Sub]] [[Alpha#Alpha#Part one]] [[Alpha#one#Sub]]\n",
    )
    .unwrap();
    let vault = Vault::open(vault_dir.path()).unwrap();
    let catalog = Catalog::open(
        vault_dir.path(),
        &local_dir.path().join("catalog-device.json"),
    )
    .unwrap();
    let source_file = vault.read_note("Alpha.md").unwrap();
    let analysis = analyze(source_text);
    let fingerprints = catalog.fingerprints("Alpha.md", source_text, &analysis);
    let ids = catalog
        .identities_or_provisional(&fingerprints, source_text)
        .unwrap();
    let ordinal = analysis
        .blocks
        .iter()
        .position(|block| block.heading_path.as_deref() == Some("Alpha#Part one"))
        .unwrap();
    let (mut index, _) = crate::index::Index::open(&local_dir.path().join("index.sqlite")).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();

    let plan = plan_block_extract(
        &vault,
        &catalog,
        &index.reader().unwrap(),
        BlockExtractRequest {
            source: BlockRef {
                note: "Alpha.md".into(),
                block_id: ids[ordinal].clone(),
            },
            destination: "Gamma.md".into(),
            title: "Gamma".into(),
            skeleton: String::new(),
            expected_source: source_file.revision,
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    commit_block_extract(
        &vault,
        &catalog,
        &local_dir.path().join("move-journals"),
        plan,
    )
    .unwrap();

    assert_eq!(
        fs::read_to_string(vault_dir.path().join("Refs.md")).unwrap(),
        "[[Gamma#Gamma#Sub]] [[Gamma#Gamma#Sub|x]] [[Gamma#Gamma#Sub]] [[Gamma#Gamma]] [[Alpha#one#Sub]]\n"
    );
}

/// Extracts the section headed `heading_path` of `Alpha.md` into `<title>.md` and returns
/// the vault folder, which also holds `Refs.md`.
fn extract_section(
    source_text: &str,
    refs: &str,
    heading_path: &str,
    title: &str,
) -> tempfile::TempDir {
    let vault_dir = tempfile::tempdir().unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    fs::write(vault_dir.path().join("Alpha.md"), source_text).unwrap();
    fs::write(vault_dir.path().join("Refs.md"), refs).unwrap();
    let vault = Vault::open(vault_dir.path()).unwrap();
    let catalog = Catalog::open(
        vault_dir.path(),
        &local_dir.path().join("catalog-device.json"),
    )
    .unwrap();
    let source_file = vault.read_note("Alpha.md").unwrap();
    let analysis = analyze(source_text);
    let fingerprints = catalog.fingerprints("Alpha.md", source_text, &analysis);
    let ids = catalog
        .identities_or_provisional(&fingerprints, source_text)
        .unwrap();
    let ordinal = analysis
        .blocks
        .iter()
        .position(|block| block.heading_path.as_deref() == Some(heading_path))
        .unwrap();
    let (mut index, _) = crate::index::Index::open(&local_dir.path().join("index.sqlite")).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let plan = plan_block_extract(
        &vault,
        &catalog,
        &index.reader().unwrap(),
        BlockExtractRequest {
            source: BlockRef {
                note: "Alpha.md".into(),
                block_id: ids[ordinal].clone(),
            },
            destination: format!("{title}.md"),
            title: title.into(),
            skeleton: String::new(),
            expected_source: source_file.revision,
            carry_over: Vec::new(),
        },
    )
    .unwrap();
    commit_block_extract(
        &vault,
        &catalog,
        &local_dir.path().join("move-journals"),
        plan,
    )
    .unwrap();
    vault_dir
}

/// A link that following resolves to a heading outside the section stays (REQ-PAT-09).
#[test]
fn extraction_leaves_a_heading_link_that_resolves_outside_the_section() {
    let source = "# Log\n\n## Week\n\n### Notes\n\na\n\n# Archive\n\n## Week\n\n### Notes\n\nb [[#Week#Notes]]\n";
    let refs = "[[Alpha#Week#Notes]] [[Alpha#Notes]] [[Alpha#week]] [[Alpha#Archive#Week#Notes]]\n";
    let vault_dir = extract_section(source, refs, "Archive", "Gamma");
    let read = |name: &str| fs::read_to_string(vault_dir.path().join(name)).unwrap();
    assert_eq!(
        read("Refs.md"),
        "[[Alpha#Week#Notes]] [[Alpha#Notes]] [[Alpha#week]] [[Gamma#Gamma#Week#Notes]]\n"
    );
    assert!(
        read("Gamma.md").contains("b [[Alpha#Week#Notes]]"),
        "{}",
        read("Gamma.md")
    );
}

/// A rewritten Markdown link stays a link: its new fragment is encoded like its path.
#[test]
fn extraction_encodes_the_new_fragment_of_a_markdown_link() {
    let source = "# Alpha\n\n## Sub\n\ntext\n\n### Part one\n\nmore\n";
    let refs = "[x](Alpha.md#Sub) [y](Alpha.md#Sub#Part%20one) [[Alpha#Sub]]\n";
    let vault_dir = extract_section(source, refs, "Alpha#Sub", "My Note");
    assert_eq!(
        fs::read_to_string(vault_dir.path().join("Refs.md")).unwrap(),
        "[x](My%20Note.md#My%20Note) [y](My%20Note.md#My%20Note#Part%20one) [[My Note#My Note]]\n"
    );
}
