use std::fs;

use notes_core::{SessionStorage, VaultSession};

#[test]
fn first_index_assigns_catalog_ids_and_note_reads_return_them() {
    let vault = tempfile::tempdir().unwrap();
    fs::write(vault.path().join("Alpha.md"), "Alpha entry\n").unwrap();
    fs::write(vault.path().join("entry.md"), "item group\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        ..SessionStorage::default()
    };

    let session = VaultSession::open_with(vault.path(), &storage, |_| {}).unwrap();
    let alpha_id = session.note_identity_id("Alpha.md").unwrap().unwrap();
    let entry_id = session.note_identity_id("entry.md").unwrap().unwrap();

    assert_ne!(alpha_id, entry_id);
    assert_eq!(
        session
            .read_note_source("Alpha.md")
            .unwrap()
            .note_entity_id
            .as_deref(),
        Some(alpha_id.as_str())
    );
}

#[test]
fn read_only_index_ids_stay_in_memory_and_are_returned_to_the_editor() {
    let vault = tempfile::tempdir().unwrap();
    fs::write(vault.path().join("Alpha.md"), "Alpha entry\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        read_only: true,
        ..SessionStorage::default()
    };

    let session = VaultSession::open_with(vault.path(), &storage, |_| {}).unwrap();
    let note_id = session.note_identity_id("Alpha.md").unwrap().unwrap();
    let source = session.read_note_source("Alpha.md").unwrap();

    assert_eq!(source.note_entity_id.as_deref(), Some(note_id.as_str()));
    assert!(source.vault_read_only);
    assert!(!vault.path().join(".notes-app").exists());
}
