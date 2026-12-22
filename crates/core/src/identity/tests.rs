use super::*;

#[test]
fn first_open_mints_an_id_and_later_opens_read_it() {
    let vault = tempfile::tempdir().unwrap();
    let first = read_or_mint(vault.path()).unwrap();
    assert_eq!(first.key.len(), 32);
    let again = read_or_mint(vault.path()).unwrap();
    assert_eq!(again.key, first.key);
    let text = std::fs::read_to_string(vault.path().join(".notes-app/vault.json")).unwrap();
    assert!(text.contains(&first.key));
    let leftovers = std::fs::read_dir(vault.path().join(".notes-app"))
        .unwrap()
        .count();
    assert_eq!(leftovers, 1, "no temporary file is left behind");
}

#[test]
fn a_broken_identity_file_is_preserved_and_writable_identity_is_refused() {
    let vault = tempfile::tempdir().unwrap();
    let file = vault.path().join(".notes-app/vault.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, r#"{ "vault_id": "../escape" }"#).unwrap();
    let error = read_or_mint(vault.path()).unwrap_err();
    assert_eq!(error.code(), "invalid_vault_identity");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        r#"{ "vault_id": "../escape" }"#
    );
}

#[test]
fn in_memory_vault_ids_are_fresh_and_valid() {
    let first = in_memory_vault_id();
    let second = in_memory_vault_id();
    assert!(valid_id(&first));
    assert_ne!(first, second);
}

#[test]
fn backup_and_recreate_preserves_the_invalid_file_before_writing_a_new_id() {
    let vault = tempfile::tempdir().unwrap();
    let file = identity_path(vault.path());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let contents = b"{ invalid identity";
    std::fs::write(&file, contents).unwrap();

    let (id, backup) = backup_and_recreate(vault.path()).unwrap();
    let backup = backup.expect("invalid identity gets a backup");
    assert_eq!(std::fs::read(backup).unwrap(), contents);
    assert_eq!(read_vault_id(vault.path()).unwrap(), Some(id));
}

#[test]
fn backup_and_recreate_refuses_to_replace_a_valid_identity() {
    let vault = tempfile::tempdir().unwrap();
    let current = read_or_mint(vault.path()).unwrap().key;
    let before = std::fs::read(identity_path(vault.path())).unwrap();
    assert!(backup_and_recreate(vault.path()).is_err());
    assert_eq!(read_vault_id(vault.path()).unwrap(), Some(current));
    assert_eq!(std::fs::read(identity_path(vault.path())).unwrap(), before);
}

#[test]
fn an_unwritable_identity_path_does_not_mint_a_local_store_key() {
    let vault = tempfile::tempdir().unwrap();
    std::fs::write(vault.path().join(".notes-app"), "item").unwrap();
    let error = read_or_mint(vault.path()).unwrap_err();
    assert_eq!(error.code(), "io");
    assert!(!vault.path().join("vaults").exists());
}

#[test]
fn a_second_folder_with_the_same_id_asks_copy_or_move() {
    let index = tempfile::tempdir().unwrap();
    let parent = tempfile::tempdir().unwrap();
    let first = parent.path().join("Alpha");
    let second = parent.path().join("Alpha copy");
    std::fs::create_dir_all(&first).unwrap();
    let first = first.canonicalize().unwrap();
    let id = resolve(index.path(), &first, read_or_mint(&first).unwrap(), None)
        .unwrap()
        .key;
    // A plain folder copy carries vault.json along.
    std::fs::create_dir_all(second.join(".notes-app")).unwrap();
    std::fs::copy(
        first.join(".notes-app/vault.json"),
        second.join(".notes-app/vault.json"),
    )
    .unwrap();
    let second = second.canonicalize().unwrap();

    let asked = resolve(index.path(), &second, read_or_mint(&second).unwrap(), None).unwrap_err();
    assert_eq!(asked.code(), "duplicate_vault_id");

    let copy = resolve(
        index.path(),
        &second,
        read_or_mint(&second).unwrap(),
        Some(DuplicateChoice::Copy),
    )
    .unwrap();
    assert_ne!(copy.key, id);
    assert_eq!(read_vault_id(&second).unwrap(), Some(copy.key.clone()));
    assert_eq!(read_vault_id(&first).unwrap(), Some(id.clone()));
    // Both now open without a question.
    resolve(index.path(), &first, read_or_mint(&first).unwrap(), None).unwrap();
    resolve(index.path(), &second, read_or_mint(&second).unwrap(), None).unwrap();
}

#[test]
fn answering_moved_keeps_one_id_and_records_the_new_path_in_vaults_json() {
    let data = tempfile::tempdir().unwrap();
    let parent = tempfile::tempdir().unwrap();
    let parent = parent.path().canonicalize().unwrap();
    let first = parent.join("Alpha");
    std::fs::create_dir_all(&first).unwrap();
    let id = resolve(data.path(), &first, read_or_mint(&first).unwrap(), None)
        .unwrap()
        .key;
    let second = parent.join("Alpha again");
    std::fs::create_dir_all(second.join(".notes-app")).unwrap();
    std::fs::copy(
        first.join(".notes-app/vault.json"),
        second.join(".notes-app/vault.json"),
    )
    .unwrap();
    let moved = resolve(
        data.path(),
        &second,
        read_or_mint(&second).unwrap(),
        Some(DuplicateChoice::Move),
    )
    .unwrap();
    assert_eq!(moved.key, id);
    let registry: Registry =
        serde_json::from_slice(&std::fs::read(data.path().join("vaults.json")).unwrap()).unwrap();
    assert_eq!(registry[&id], std::slice::from_ref(&second));
}

#[test]
fn a_moved_vault_keeps_its_id_without_asking() {
    let index = tempfile::tempdir().unwrap();
    let parent = tempfile::tempdir().unwrap();
    let before = parent.path().join("Alpha");
    std::fs::create_dir_all(&before).unwrap();
    let before = before.canonicalize().unwrap();
    let id = resolve(index.path(), &before, read_or_mint(&before).unwrap(), None)
        .unwrap()
        .key;
    let after = parent.path().canonicalize().unwrap().join("Beta");
    std::fs::rename(&before, &after).unwrap();
    let moved = resolve(index.path(), &after, read_or_mint(&after).unwrap(), None).unwrap();
    assert_eq!(moved.key, id);
}

#[cfg(unix)]
#[test]
fn a_linked_app_folder_is_refused_before_anything_is_written_through_it() {
    let vault = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), vault.path().join(".notes-app")).unwrap();

    let error = read_or_mint(vault.path()).unwrap_err();
    assert!(!should_open_read_only(&error, vault.path()), "{error}");
    assert!(
        error.to_string().contains("must be a real folder"),
        "{error}"
    );
    assert!(backup_and_recreate(vault.path()).is_err());
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);

    // An identity already on the far side is left exactly as it is.
    let file = outside.path().join(VAULT_FILE);
    std::fs::write(&file, "not json").unwrap();
    assert!(backup_and_recreate(vault.path()).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "not json");
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 1);
}
