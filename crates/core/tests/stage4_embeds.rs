//! Embed resolution returns portable identity hints, never reusable source offsets.

use notes_core::session::VaultSession;
use std::fs;

fn open(source: &str) -> (VaultSession, tempfile::TempDir, tempfile::TempDir) {
    let vault = tempfile::tempdir().unwrap();
    let index = tempfile::tempdir().unwrap();
    fs::write(vault.path().join("A.md"), source).unwrap();
    let session = VaultSession::open(vault.path(), index.path(), |_| {}).unwrap();
    (session, vault, index)
}

#[test]
fn block_and_heading_slices_resolve_by_portable_identity_and_heading_path() {
    let (session, _vault, _index) =
        open("# Alpha\n\nA paragraph ^portable\n\n## Entry\n\nSection text.\n");

    let block = session.embed_slice("A.md", "^portable").unwrap().unwrap();
    assert_eq!(block.anchor.as_deref(), Some("portable"));
    assert_eq!(block.line, Some(3));
    assert!(!block.ambiguous);

    let heading = session.embed_slice("A.md", "Alpha#Entry").unwrap().unwrap();
    assert_eq!(heading.heading_path.as_deref(), Some("Alpha#Entry"));
    assert_eq!(heading.line, Some(5));
    assert!(!heading.ambiguous);

    let short_heading = session.embed_slice("A.md", "Entry").unwrap().unwrap();
    assert_eq!(short_heading.heading_path.as_deref(), Some("Alpha#Entry"));
}

#[test]
fn unknown_slice_identity_is_read_only_instead_of_returning_a_location() {
    let (session, _vault, _index) = open("A paragraph.\n");
    assert!(session.embed_slice("A.md", "^missing").unwrap().is_none());
}
