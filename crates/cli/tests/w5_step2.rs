use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use notes_core::catalog::Catalog;

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        Self::new_in(&std::env::temp_dir())
    }

    fn new_in(parent: &Path) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = parent.join(format!(
            "notes-cli-w5-step2-{}-{unique}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn output_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[cfg(unix)]
fn run_as_unprivileged(command: &mut Command, temp: &TestDirectory) {
    use std::os::unix::{fs::MetadataExt, process::CommandExt};

    if fs::metadata(temp.path()).unwrap().uid() == 0 {
        command.uid(65_534);
    }
}

fn seed_catalog_property(vault: &Path, state_path: &Path, device_id: &str, value: &str) {
    fs::create_dir_all(vault.join(".notes-app")).unwrap();
    fs::create_dir_all(state_path.parent().unwrap()).unwrap();
    fs::write(
        state_path,
        serde_json::to_vec(&serde_json::json!({
            "device_id": device_id,
            "last_sequence": 0,
            "local_counter": 0
        }))
        .unwrap(),
    )
    .unwrap();
    let catalog = Catalog::open(vault, state_path).unwrap();
    assert_eq!(catalog.device_id(), device_id);
    catalog
        .set_app_property("note-a", "status", value.into(), &[])
        .unwrap();
}

fn copy_catalog_device(source_vault: &Path, destination_vault: &Path, device_id: &str) {
    let source = source_vault.join(".notes-app/catalog").join(device_id);
    let destination = destination_vault.join(".notes-app/catalog").join(device_id);
    fs::create_dir_all(&destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
    }
}

fn create_draft_store(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let connection = rusqlite::Connection::open(path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE drafts(path TEXT PRIMARY KEY, text TEXT NOT NULL, updated_at INTEGER NOT NULL);
             INSERT INTO drafts VALUES('Alpha.md', 'unsaved text', 1);",
        )
        .unwrap();
}

#[test]
fn index_and_doctor_require_the_sync_settings_directory() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let index = temp.path().join("index.sqlite");
    fs::create_dir(&vault).unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("status")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .output()
        .unwrap();
    assert_eq!(status.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&status.stderr).contains("--settings-dir"));

    let doctor = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("doctor")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .output()
        .unwrap();
    assert_eq!(doctor.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&doctor.stderr).contains("--settings-dir"));
}

#[test]
fn index_status_reports_a_missing_index_without_creating_it_for_an_empty_vault() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let index = temp.path().join("not-created/nested/index.sqlite");
    fs::create_dir(&vault).unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("status")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(temp.path())
        .output()
        .unwrap();

    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    assert!(output_text(&status).contains("status\tmissing"));
    assert!(!index.exists());
    assert!(!index.parent().unwrap().exists());
    assert!(!vault.join(".notes-app").exists());
}

#[test]
fn index_status_rejects_an_invalid_existing_database_without_changing_it() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let index = temp.path().join("index/index.sqlite");
    let invalid_database = b"not a SQLite database";
    fs::create_dir(&vault).unwrap();
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    fs::write(&index, invalid_database).unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("status")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(temp.path())
        .output()
        .unwrap();

    assert_eq!(status.status.code(), Some(1));
    assert_eq!(fs::read(&index).unwrap(), invalid_database);
    assert!(!vault.join(".notes-app").exists());
}

#[test]
fn index_status_rejects_a_wal_database_without_the_index_schema() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let index = temp.path().join("index/index.sqlite");
    fs::create_dir(&vault).unwrap();
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    let database = rusqlite::Connection::open(&index).unwrap();
    database.pragma_update(None, "journal_mode", "WAL").unwrap();
    drop(database);

    let status = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("status")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(temp.path())
        .output()
        .unwrap();

    assert_eq!(status.status.code(), Some(1));
    assert!(!output_text(&status).contains("status\tready"));
}

#[test]
fn index_status_and_rebuild_reject_missing_schema_objects_before_catalog_writes() {
    for sql in ["DROP TABLE task_statuses;", "DROP INDEX idx_blocks_parent;"] {
        let temp = TestDirectory::new();
        let vault = temp.path().join("vault");
        let index = temp.path().join("index/index.sqlite");
        let settings = temp.path().join("settings");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&settings).unwrap();
        let (index_db, _) = notes_core::index::Index::open(&index).unwrap();
        drop(index_db);

        let database = rusqlite::Connection::open(&index).unwrap();
        let version_before: i64 = database
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        database.execute_batch(sql).unwrap();
        let version_after: i64 = database
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version_before, version_after);
        drop(database);

        let catalog_dir = vault.join(".notes-app/catalog");
        let state_path = Catalog::device_state_path_for(&index);
        let status = Command::new(env!("CARGO_BIN_EXE_notes"))
            .arg("index")
            .arg("status")
            .arg(&vault)
            .arg("--index")
            .arg(&index)
            .arg("--settings-dir")
            .arg(&settings)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
        assert!(output_text(&status).contains("status\tnot_ready"));
        assert!(!output_text(&status).contains("status\tready"));
        assert!(!catalog_dir.exists());
        assert!(!state_path.exists());

        let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
            .arg("index")
            .arg("rebuild")
            .arg(&vault)
            .arg("--index")
            .arg(&index)
            .arg("--settings-dir")
            .arg(&settings)
            .output()
            .unwrap();
        assert_eq!(rebuild.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&rebuild.stderr).contains("schema is incomplete"),
            "{}",
            String::from_utf8_lossy(&rebuild.stderr)
        );
        assert!(!catalog_dir.exists());
        assert!(!state_path.exists());
    }
}

#[test]
fn index_rebuild_recovers_a_non_sqlite_index() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let index = temp.path().join("index/index.sqlite");
    let settings = temp.path().join("settings");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    fs::create_dir_all(&settings).unwrap();
    fs::write(&index, b"not a SQLite database").unwrap();

    let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();

    assert!(
        rebuild.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuild.stderr)
    );
    assert!(output_text(&rebuild).contains("index_recovered\t"));
    assert!(output_text(&rebuild).contains("status\trebuilt"));
    let database = rusqlite::Connection::open(&index).unwrap();
    let check: String = database
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(check, "ok");
}

#[cfg(unix)]
#[test]
fn transfer_import_and_export_fail_after_reporting_io_skips() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TestDirectory::new_in(Path::new("/tmp"));
    let source = temp.path().join("source");
    let imported = temp.path().join("imported");
    let export_vault = temp.path().join("export-vault");
    let exported = temp.path().join("exported");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&imported).unwrap();
    fs::create_dir_all(&export_vault).unwrap();
    fs::create_dir_all(&exported).unwrap();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&imported, fs::Permissions::from_mode(0o777)).unwrap();
    fs::set_permissions(&export_vault, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&exported, fs::Permissions::from_mode(0o777)).unwrap();

    let unreadable_source = source.join("unreadable.md");
    fs::write(&unreadable_source, "source").unwrap();
    fs::set_permissions(&unreadable_source, fs::Permissions::from_mode(0o000)).unwrap();
    let mut import_command = Command::new(env!("CARGO_BIN_EXE_notes"));
    run_as_unprivileged(&mut import_command, &temp);
    let import = import_command
        .arg("transfer")
        .arg("import")
        .arg(&source)
        .arg(&imported)
        .output()
        .unwrap();
    assert_eq!(import.status.code(), Some(1));
    assert!(output_text(&import).contains("skipped\t1"));
    assert!(output_text(&import).contains("unreadable.md"));

    let unreadable_note = export_vault.join("unreadable.md");
    fs::write(&unreadable_note, "note").unwrap();
    fs::set_permissions(&unreadable_note, fs::Permissions::from_mode(0o000)).unwrap();
    let mut export_command = Command::new(env!("CARGO_BIN_EXE_notes"));
    run_as_unprivileged(&mut export_command, &temp);
    let export = export_command
        .arg("transfer")
        .arg("export")
        .arg(&export_vault)
        .arg(&exported)
        .output()
        .unwrap();
    assert_eq!(export.status.code(), Some(1));
    assert!(output_text(&export).contains("skipped\t1"));
    assert!(output_text(&export).contains("unreadable.md"));
}

#[cfg(unix)]
#[test]
fn index_rebuild_fails_after_reporting_an_unreadable_folder() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TestDirectory::new_in(Path::new("/tmp"));
    let vault = temp.path().join("vault");
    let blocked = vault.join("blocked");
    let index = temp.path().join("index/index.sqlite");
    let settings = temp.path().join("settings");
    fs::create_dir_all(&blocked).unwrap();
    fs::write(blocked.join("entry.md"), "entry").unwrap();
    fs::create_dir_all(&settings).unwrap();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&vault, fs::Permissions::from_mode(0o777)).unwrap();
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).unwrap();

    let mut rebuild_command = Command::new(env!("CARGO_BIN_EXE_notes"));
    run_as_unprivileged(&mut rebuild_command, &temp);
    let rebuild = rebuild_command
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(rebuild.status.code(), Some(1));
    assert!(output_text(&rebuild).contains("status\trebuilt"));
    assert!(output_text(&rebuild).contains("added\t0"));
    assert!(output_text(&rebuild).contains("unreadable\t"));
    assert!(output_text(&rebuild).contains("blocked"));
    assert!(String::from_utf8_lossy(&rebuild.stderr).contains("unreadable"));
}

#[cfg(unix)]
#[test]
fn index_rebuild_fails_after_reporting_an_unreadable_file() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TestDirectory::new_in(Path::new("/tmp"));
    let vault = temp.path().join("vault");
    let unreadable = vault.join("entry.md");
    let index = temp.path().join("index/index.sqlite");
    let settings = temp.path().join("settings");
    fs::create_dir_all(&vault).unwrap();
    fs::write(&unreadable, "entry").unwrap();
    fs::create_dir_all(&settings).unwrap();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&vault, fs::Permissions::from_mode(0o777)).unwrap();
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();

    let mut rebuild_command = Command::new(env!("CARGO_BIN_EXE_notes"));
    run_as_unprivileged(&mut rebuild_command, &temp);
    let rebuild = rebuild_command
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o644)).unwrap();

    assert_eq!(rebuild.status.code(), Some(1));
    assert!(output_text(&rebuild).contains("status\trebuilt"));
    assert!(output_text(&rebuild).contains("unreadable\t"));
    assert!(output_text(&rebuild).contains("entry.md"));
    assert!(String::from_utf8_lossy(&rebuild.stderr).contains("unreadable"));
}

#[cfg(unix)]
#[test]
fn doctor_fails_when_an_unreadable_folder_is_omitted_from_the_scan() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let locked = vault.join("Locked");
    let index = temp.path().join("index.sqlite");
    fs::create_dir_all(&locked).unwrap();
    fs::write(locked.join("Alpha.md"), "A neutral entry.\n").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o0)).unwrap();

    if fs::read_dir(&locked).is_ok() {
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }

    let doctor = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("doctor")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(temp.path())
        .output();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    let doctor = doctor.unwrap();

    assert_eq!(doctor.status.code(), Some(1));
    assert!(
        output_text(&doctor).contains("vault_diagnostic\t\"Locked\"\tUnreadableFolder"),
        "{}",
        output_text(&doctor)
    );
}

#[test]
fn failed_index_open_does_not_recover_or_append_to_the_catalog() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let index = temp.path().join("index.sqlite");
    let state_path = Catalog::device_state_path_for(&index);
    fs::create_dir(&vault).unwrap();
    fs::write(vault.join("Alpha.md"), "A neutral entry.\n").unwrap();
    fs::create_dir(&index).unwrap();
    seed_catalog_property(&vault, &state_path, "device-a", "value_item");

    let stale_state = serde_json::to_vec(&serde_json::json!({
        "device_id": "device-a",
        "last_sequence": 0,
        "local_counter": 0
    }))
    .unwrap();
    fs::write(&state_path, &stale_state).unwrap();
    let events_before = Catalog::open_read_only(&vault).unwrap().events();
    assert!(!fs::read_dir(temp.path()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("restore-")
    }));

    let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(temp.path())
        .output()
        .unwrap();

    assert_eq!(rebuild.status.code(), Some(1));
    assert_eq!(fs::read(&state_path).unwrap(), stale_state);
    assert_eq!(
        Catalog::open_read_only(&vault).unwrap().events(),
        events_before
    );
    assert!(!fs::read_dir(temp.path()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("restore-")
    }));
}

#[test]
fn index_rebuild_indexes_notes_when_a_declared_schema_is_invalid() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let index = temp.path().join("index/index.sqlite");
    let invalid_schema = b"{ invalid";
    let schema = vault.join(".notes-app/schemas/entry.schema.json");
    fs::create_dir_all(schema.parent().unwrap()).unwrap();
    fs::write(&schema, invalid_schema).unwrap();
    fs::write(vault.join("Alpha.md"), "# Alpha\nA neutral entry.\n").unwrap();

    let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(temp.path())
        .output()
        .unwrap();

    assert!(
        rebuild.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuild.stderr)
    );
    assert!(output_text(&rebuild).contains("status\trebuilt"));
    assert_eq!(fs::read(&schema).unwrap(), invalid_schema);

    let search = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("search")
        .arg(&vault)
        .arg("Alpha")
        .arg("--index")
        .arg(&index)
        .output()
        .unwrap();
    assert!(
        search.status.success(),
        "{}",
        String::from_utf8_lossy(&search.stderr)
    );
    assert!(output_text(&search).contains("Alpha.md"));
}

#[test]
fn transfer_cli_preserves_bom_crlf_and_unicode_and_handles_empty_workspaces() {
    let temp = TestDirectory::new();
    let source = temp.path().join("vault");
    let note = source.join("資料/Δelta.md");
    let exported = temp.path().join("exported");
    let imported = temp.path().join("imported");
    let content = "\u{feff}---\r\nfield_label: \"café 🌱\"\r\n---\r\n# Δelta\r\n";
    fs::create_dir_all(note.parent().unwrap()).unwrap();
    fs::write(&note, content.as_bytes()).unwrap();
    fs::create_dir(&imported).unwrap();

    let export = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("export")
        .arg(&source)
        .arg(&exported)
        .output()
        .unwrap();
    assert!(
        export.status.success(),
        "{}",
        String::from_utf8_lossy(&export.stderr)
    );
    assert_eq!(
        fs::read(exported.join("資料/Δelta.md")).unwrap(),
        content.as_bytes()
    );

    let import = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("import")
        .arg(&exported)
        .arg(&imported)
        .output()
        .unwrap();
    assert!(
        import.status.success(),
        "{}",
        String::from_utf8_lossy(&import.stderr)
    );
    assert_eq!(
        fs::read(imported.join("資料/Δelta.md")).unwrap(),
        content.as_bytes()
    );

    let empty_vault = temp.path().join("empty-vault");
    let empty_export = temp.path().join("empty-export");
    let empty_import = temp.path().join("empty-import");
    let empty_backup = temp.path().join("empty-backup");
    fs::create_dir(&empty_vault).unwrap();
    fs::create_dir(&empty_import).unwrap();

    let empty_export_result = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("export")
        .arg(&empty_vault)
        .arg(&empty_export)
        .output()
        .unwrap();
    assert!(
        empty_export_result.status.success(),
        "{}",
        String::from_utf8_lossy(&empty_export_result.stderr)
    );
    assert!(output_text(&empty_export_result).contains("copied\t0"));

    let empty_import_result = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("import")
        .arg(&empty_vault)
        .arg(&empty_import)
        .output()
        .unwrap();
    assert!(
        empty_import_result.status.success(),
        "{}",
        String::from_utf8_lossy(&empty_import_result.stderr)
    );
    assert!(output_text(&empty_import_result).contains("copied\t0"));

    let empty_backup_result = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("backup")
        .arg(&empty_vault)
        .arg(&empty_backup)
        .output()
        .unwrap();
    assert!(
        empty_backup_result.status.success(),
        "{}",
        String::from_utf8_lossy(&empty_backup_result.stderr)
    );
    assert!(output_text(&empty_backup_result).contains("files\t0"));
    assert!(empty_backup.join("manifest.json").exists());
}

#[test]
fn transfer_backup_can_exclude_selected_sections() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let backup = temp.path().join("backup");
    for (path, text) in [
        ("schemas/schema.json", "{}"),
        ("catalog/device/segment.json", "{}"),
        ("views/view.json", "{}"),
    ] {
        let path = vault.join(".notes-app").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    let result = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("backup")
        .arg(&vault)
        .arg(&backup)
        .arg("--exclude-data-model")
        .arg("--exclude-catalog")
        .output()
        .unwrap();

    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let entries: Vec<notes_core::transfer::ManifestEntry> =
        serde_json::from_slice(&fs::read(backup.join("manifest.json")).unwrap()).unwrap();
    let paths = entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect::<Vec<_>>();
    assert!(!paths.contains(&".notes-app/schemas/schema.json"));
    assert!(!paths.contains(&".notes-app/catalog/device/segment.json"));
    assert!(paths.contains(&".notes-app/views/view.json"));
}

#[test]
fn transfer_backup_can_include_a_verified_draft_snapshot() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let drafts = temp.path().join("local/vaults/fixture-vault/drafts.sqlite");
    let backup = temp.path().join("backup");
    fs::create_dir_all(vault.join(".notes-app")).unwrap();
    fs::create_dir_all(drafts.parent().unwrap()).unwrap();
    fs::write(
        vault.join(".notes-app/vault.json"),
        r#"{"vault_id":"fixture-vault"}"#,
    )
    .unwrap();
    let connection = rusqlite::Connection::open(&drafts).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE drafts(path TEXT PRIMARY KEY, text TEXT NOT NULL, updated_at INTEGER NOT NULL);
             INSERT INTO drafts VALUES('Alpha.md', 'unsaved text', 1);",
        )
        .unwrap();
    drop(connection);

    let result = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("backup")
        .arg(&vault)
        .arg(&backup)
        .arg("--drafts")
        .arg(&drafts)
        .arg("--vault-id")
        .arg("fixture-vault")
        .output()
        .unwrap();

    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let manifest = notes_core::transfer::find_draft_backup(&backup).unwrap();
    assert_eq!(manifest.vault_identity, "fixture-vault");
    let entries: Vec<notes_core::transfer::ManifestEntry> =
        serde_json::from_slice(&fs::read(backup.join("manifest.json")).unwrap()).unwrap();
    let entry = entries
        .iter()
        .find(|entry| entry.path == notes_core::transfer::DRAFT_BACKUP_PATH)
        .unwrap();
    assert_eq!(entry.vault_identity.as_deref(), Some("fixture-vault"));
    let snapshot = rusqlite::Connection::open(manifest.path).unwrap();
    let text: String = snapshot
        .query_row("SELECT text FROM drafts WHERE path='Alpha.md'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(text, "unsaved text");
}

#[test]
fn transfer_backup_rejects_a_vault_id_that_does_not_match_the_vault_or_draft_store() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let drafts_a = temp.path().join("local/vaults/vault-a/drafts.sqlite");
    let drafts_b = temp.path().join("local/vaults/vault-b/drafts.sqlite");
    let backup_wrong_vault = temp.path().join("backup-wrong-vault");
    let backup_wrong_store = temp.path().join("backup-wrong-store");
    fs::create_dir_all(vault.join(".notes-app")).unwrap();
    fs::write(
        vault.join(".notes-app/vault.json"),
        r#"{"vault_id":"vault-a"}"#,
    )
    .unwrap();
    create_draft_store(&drafts_a);
    create_draft_store(&drafts_b);

    let wrong_vault = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("backup")
        .arg(&vault)
        .arg(&backup_wrong_vault)
        .arg("--drafts")
        .arg(&drafts_a)
        .arg("--vault-id")
        .arg("vault-b")
        .output()
        .unwrap();
    assert_eq!(wrong_vault.status.code(), Some(1));
    assert!(!backup_wrong_vault.exists());

    let wrong_store = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("backup")
        .arg(&vault)
        .arg(&backup_wrong_store)
        .arg("--drafts")
        .arg(&drafts_b)
        .arg("--vault-id")
        .arg("vault-a")
        .output()
        .unwrap();
    assert_eq!(wrong_store.status.code(), Some(1));
    assert!(!backup_wrong_store.exists());

    #[cfg(unix)]
    {
        let linked_drafts = temp.path().join("linked/vaults/vault-a/drafts.sqlite");
        let linked_backup = temp.path().join("backup-linked-store");
        fs::create_dir_all(linked_drafts.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&drafts_b, &linked_drafts).unwrap();

        let linked_store = Command::new(env!("CARGO_BIN_EXE_notes"))
            .arg("transfer")
            .arg("backup")
            .arg(&vault)
            .arg(&linked_backup)
            .arg("--drafts")
            .arg(&linked_drafts)
            .arg("--vault-id")
            .arg("vault-a")
            .output()
            .unwrap();
        assert_eq!(linked_store.status.code(), Some(1));
        assert!(!linked_backup.exists());
    }
}

#[test]
fn simultaneous_index_rebuilds_leave_a_readable_index() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let index = temp.path().join("index/index.sqlite");
    let settings = temp.path().to_path_buf();
    fs::create_dir(&vault).unwrap();
    fs::write(vault.join("Alpha.md"), "# Alpha\r\nA neutral entry.\r\n").unwrap();

    let start = std::sync::Arc::new(std::sync::Barrier::new(3));
    let rebuild = |start: std::sync::Arc<std::sync::Barrier>| {
        let vault = vault.clone();
        let index = index.clone();
        let settings = settings.clone();
        std::thread::spawn(move || {
            start.wait();
            Command::new(env!("CARGO_BIN_EXE_notes"))
                .arg("index")
                .arg("rebuild")
                .arg(vault)
                .arg("--index")
                .arg(index)
                .arg("--settings-dir")
                .arg(settings)
                .output()
                .unwrap()
        })
    };
    let first = rebuild(start.clone());
    let second = rebuild(start.clone());
    start.wait();
    let first = first.join().unwrap();
    let second = second.join().unwrap();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );

    let status = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("status")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    assert!(output_text(&status).contains("status\tready"));
}

#[test]
fn index_transfer_catalog_and_doctor_subcommands_use_core_and_have_stable_reports() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let sync_root = temp.path().join("synced");
    let settings = temp.path().join("app-data");
    let index = temp.path().join("index/vaults/fixture/index.sqlite");
    let export = temp.path().join("export");
    let imported = temp.path().join("imported");
    let backup = temp.path().join("backup");
    fs::create_dir_all(vault.join(".notes-app")).unwrap();
    fs::create_dir_all(&settings).unwrap();
    fs::create_dir_all(&sync_root).unwrap();
    fs::write(
        vault.join("Alpha.md"),
        "\u{feff}# Alpha\r\nA neutral entry with café 🌱.\r\n",
    )
    .unwrap();
    fs::write(vault.join("Unreadable.md"), [0xff, 0xfe]).unwrap();
    fs::write(
        settings.join("sync.json"),
        serde_json::to_vec(&serde_json::json!({"sync_roots":[sync_root]})).unwrap(),
    )
    .unwrap();
    let peer_vault = temp.path().join("peer-vault");
    seed_catalog_property(
        &vault,
        &settings.join("catalog-a.json"),
        "device-a",
        "first",
    );
    seed_catalog_property(
        &peer_vault,
        &settings.join("catalog-b.json"),
        "device-b",
        "second",
    );
    copy_catalog_device(&peer_vault, &vault, "device-b");
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    fs::create_dir_all(&imported).unwrap();

    let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert!(
        rebuild.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuild.stderr)
    );
    assert!(output_text(&rebuild).contains("status\trebuilt"));

    let status_args = ["index", "status"];
    let mut status_command = Command::new(env!("CARGO_BIN_EXE_notes"));
    status_command
        .args(status_args)
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings);
    let status_first = status_command.output().unwrap();
    let mut status_command = Command::new(env!("CARGO_BIN_EXE_notes"));
    status_command
        .args(status_args)
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings);
    let status_second = status_command.output().unwrap();
    assert!(status_first.status.success());
    assert_eq!(status_first.stdout, status_second.stdout);
    assert!(output_text(&status_first).contains("status\tready"));

    let devices = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("catalog")
        .arg("devices")
        .arg(&vault)
        .output()
        .unwrap();
    assert!(
        devices.status.success(),
        "{}",
        String::from_utf8_lossy(&devices.stderr)
    );
    let device_output = output_text(&devices);
    assert!(device_output.contains("device\tretired\tlast_sequence\tacknowledged_checkpoints"));
    assert!(
        device_output.contains("\"device-a\"\tfalse\t2\t[]"),
        "{device_output}"
    );
    assert!(
        device_output.contains("\"device-b\"\tfalse\t2\t[]"),
        "{device_output}"
    );

    let conflicts = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("catalog")
        .arg("conflicts")
        .arg(&vault)
        .output()
        .unwrap();
    assert!(
        conflicts.status.success(),
        "{}",
        String::from_utf8_lossy(&conflicts.stderr)
    );
    let conflict_output = output_text(&conflicts);
    assert!(conflict_output.contains("conflicts\t1"));
    assert!(conflict_output.contains("property_conflict\t\"note-a\"\t\"status\"\t"));
    assert!(conflict_output.contains("device-a:2"));
    assert!(conflict_output.contains("device-b:2"));

    let checkpoint = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("catalog")
        .arg("checkpoint")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert!(
        checkpoint.status.success(),
        "{}",
        String::from_utf8_lossy(&checkpoint.stderr)
    );
    assert!(output_text(&checkpoint).starts_with("checkpoint\t"));

    let export_result = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("export")
        .arg(&vault)
        .arg(&export)
        .output()
        .unwrap();
    assert!(
        export_result.status.success(),
        "{}",
        String::from_utf8_lossy(&export_result.stderr)
    );
    assert_eq!(
        fs::read(export.join("Alpha.md")).unwrap(),
        fs::read(vault.join("Alpha.md")).unwrap()
    );
    assert!(!export.join(".notes-app").exists());

    let import_result = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("import")
        .arg(&export)
        .arg(&imported)
        .output()
        .unwrap();
    assert!(
        import_result.status.success(),
        "{}",
        String::from_utf8_lossy(&import_result.stderr)
    );
    assert!(imported.join("Alpha.md").exists());
    assert!(output_text(&import_result).contains("copied\t"));

    let backup_result = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("transfer")
        .arg("backup")
        .arg(&vault)
        .arg(&backup)
        .output()
        .unwrap();
    assert!(
        backup_result.status.success(),
        "{}",
        String::from_utf8_lossy(&backup_result.stderr)
    );
    assert!(backup.join("manifest.json").exists());
    assert!(output_text(&backup_result).contains("manifest\t"));

    let doctor = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("doctor")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert!(
        doctor.status.success(),
        "{}",
        String::from_utf8_lossy(&doctor.stderr)
    );
    let doctor_text = output_text(&doctor);
    assert!(doctor_text.contains("encoding\t\"Alpha.md\"\tvalid_utf8"));
    assert!(doctor_text.contains("encoding\t\"Unreadable.md\"\tinvalid_utf8"));
    assert!(!doctor_text.contains("sync_root"));

    let inside_vault = vault.join("index.sqlite");
    let refused = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&inside_vault)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(1));
    assert!(!inside_vault.exists());

    let unresolved_inside = temp.path().join("absent/../vault/index-via-dotdot.sqlite");
    let refused = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&unresolved_inside)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(1));
    assert!(!vault.join("index-via-dotdot.sqlite").exists());
    assert!(!temp.path().join("absent").exists());

    #[cfg(unix)]
    {
        let linked_store = temp.path().join("linked/index.sqlite");
        fs::create_dir_all(linked_store.parent().unwrap()).unwrap();
        let in_vault_target = vault.join("through-link.sqlite");
        std::os::unix::fs::symlink(&in_vault_target, &linked_store).unwrap();
        let refused = Command::new(env!("CARGO_BIN_EXE_notes"))
            .arg("index")
            .arg("rebuild")
            .arg(&vault)
            .arg("--index")
            .arg(&linked_store)
            .arg("--settings-dir")
            .arg(&settings)
            .output()
            .unwrap();
        assert_eq!(refused.status.code(), Some(1));
        assert!(!in_vault_target.exists());
    }
}

#[test]
fn index_and_doctor_reject_declared_sync_root_storage() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let sync_root = temp.path().join("synced");
    let settings = temp.path().join("app-data");
    let index = sync_root.join("index/vault.sqlite");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&settings).unwrap();
    fs::create_dir_all(&sync_root).unwrap();
    fs::write(
        settings.join("sync.json"),
        serde_json::to_vec(&serde_json::json!({"sync_roots":[sync_root]})).unwrap(),
    )
    .unwrap();

    let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert_eq!(rebuild.status.code(), Some(1));
    assert!(!index.exists());
    assert!(!index.parent().unwrap().exists());

    let doctor = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("doctor")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert_eq!(doctor.status.code(), Some(1));
    assert!(output_text(&doctor).contains("sync_root\tindex\t"));
}

#[test]
fn index_and_doctor_reject_a_declared_sync_root_that_does_not_exist_yet() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let sync_root = temp.path().join("not-created/synced");
    let settings = temp.path().join("app-data");
    let index = sync_root.join("index/vault.sqlite");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&settings).unwrap();
    fs::write(
        settings.join("sync.json"),
        serde_json::to_vec(&serde_json::json!({"sync_roots":[sync_root]})).unwrap(),
    )
    .unwrap();

    let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert_eq!(rebuild.status.code(), Some(1));
    assert!(!index.exists());
    assert!(!index.parent().unwrap().exists());

    let doctor = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("doctor")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert_eq!(doctor.status.code(), Some(1));
    assert!(output_text(&doctor).contains("sync_root\tindex\t"));
}

#[test]
fn index_rebuild_refuses_invalid_sync_settings_before_creating_the_index() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let sync_root = temp.path().join("not-created/synced");
    let settings = temp.path().join("app-data");
    let index = sync_root.join("index/vault.sqlite");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&settings).unwrap();
    fs::write(
        settings.join("sync.json"),
        serde_json::to_vec(&serde_json::json!({
            "sync_roots": [sync_root],
            "unexpected": true
        }))
        .unwrap(),
    )
    .unwrap();

    let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("index")
        .arg("rebuild")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();

    assert_eq!(rebuild.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rebuild.stderr).contains("sync.json"));
    assert!(!index.exists());
    assert!(!index.parent().unwrap().exists());

    let doctor = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("doctor")
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();
    assert_eq!(doctor.status.code(), Some(1));
    assert!(output_text(&doctor).contains("sync_settings\tignored\t"));
}

#[test]
fn index_rebuild_refuses_to_replace_files_that_are_not_an_index() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let store = temp.path().join("store");
    let settings = temp.path().join("settings");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&settings).unwrap();
    fs::write(vault.join("Alpha.md"), "A neutral entry.\n").unwrap();
    create_draft_store(&store.join("drafts.sqlite"));
    fs::write(store.join("entry.txt"), "A neutral entry.\n").unwrap();
    let other = rusqlite::Connection::open(store.join("other.sqlite")).unwrap();
    other
        .execute_batch("CREATE TABLE item(name TEXT); PRAGMA user_version = 3;")
        .unwrap();
    drop(other);

    for name in ["drafts.sqlite", "entry.txt", "other.sqlite"] {
        let path = store.join(name);
        let before = fs::read(&path).unwrap();
        let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
            .args(["index", "rebuild"])
            .arg(&vault)
            .arg("--index")
            .arg(&path)
            .arg("--settings-dir")
            .arg(&settings)
            .output()
            .unwrap();

        assert_eq!(rebuild.status.code(), Some(1), "{name}");
        assert!(
            String::from_utf8_lossy(&rebuild.stderr).contains("is not a notes index"),
            "{name}: {}",
            String::from_utf8_lossy(&rebuild.stderr)
        );
        assert_eq!(fs::read(&path).unwrap(), before, "{name}");
    }
    assert!(!vault.join(".notes-app").exists());
}

#[test]
fn catalog_checkpoint_does_not_register_a_device_for_an_unknown_store() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let settings = temp.path().join("settings");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&settings).unwrap();

    let checkpoint = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(["catalog", "checkpoint"])
        .arg(&vault)
        .arg("--index")
        .arg(temp.path().join("absent/index.sqlite"))
        .arg("--settings-dir")
        .arg(&settings)
        .output()
        .unwrap();

    assert_eq!(checkpoint.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&checkpoint.stderr).contains("no device state"));
    assert!(!vault.join(".notes-app").exists());
    assert!(!temp.path().join("absent/device.json").exists());
}

#[test]
fn index_rebuild_and_checkpoint_on_the_app_index_stay_one_catalog_device() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("Alpha.md"), "A neutral entry.\n").unwrap();
    let session = notes_core::session::VaultSession::open(&vault, &app_data, |_| {}).unwrap();
    let index = session.store_dir().unwrap().join("index.sqlite");
    drop(session);

    for command in [["index", "rebuild"], ["catalog", "checkpoint"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_notes"))
            .args(command)
            .arg(&vault)
            .arg("--index")
            .arg(&index)
            .arg("--settings-dir")
            .arg(&app_data)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let catalog = Catalog::open_read_only(&vault).unwrap();
    assert_eq!(catalog.devices().len(), 1);
}

#[test]
fn transfer_export_fails_when_a_destination_file_blocks_a_folder() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let exported = temp.path().join("exported");
    fs::create_dir_all(vault.join("group")).unwrap();
    fs::create_dir_all(&exported).unwrap();
    fs::write(vault.join("group/Alpha.md"), "A neutral entry.\n").unwrap();
    fs::write(exported.join("group"), "kept").unwrap();

    let export = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(["transfer", "export"])
        .arg(&vault)
        .arg(&exported)
        .output()
        .unwrap();

    assert_eq!(export.status.code(), Some(1));
    assert!(output_text(&export).contains("skipped\t1"));
    assert_eq!(fs::read_to_string(exported.join("group")).unwrap(), "kept");
}
