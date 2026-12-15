use super::*;

#[cfg(unix)]
#[test]
fn import_preserves_hidden_files_and_never_follows_symlinks_or_overwrites() {
    use std::os::unix::fs::symlink;
    let source = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    fs::create_dir_all(source.path().join(".obsidian")).unwrap();
    fs::write(source.path().join(".obsidian/app.json"), "keep").unwrap();
    fs::write(source.path().join(".hidden"), "hidden").unwrap();
    fs::write(source.path().join("note.md"), "source").unwrap();
    fs::write(dest.path().join("note.md"), "existing").unwrap();
    symlink(
        source.path().join("note.md"),
        source.path().join("alias.md"),
    )
    .unwrap();
    let report = import_vault(source.path(), dest.path()).unwrap();
    assert_eq!(fs::read(dest.path().join("note.md")).unwrap(), b"existing");
    assert_eq!(
        fs::read(dest.path().join("note (imported 2).md")).unwrap(),
        b"source"
    );
    assert_eq!(
        fs::read(dest.path().join(".obsidian/app.json")).unwrap(),
        b"keep"
    );
    assert_eq!(fs::read(dest.path().join(".hidden")).unwrap(), b"hidden");
    assert_eq!(report.skipped.len(), 1);
}

#[test]
fn obsidian_export_excludes_app_data_and_backup_verifies_manifest() {
    let vault = tempfile::tempdir().unwrap();
    fs::create_dir_all(vault.path().join(".notes-app/schemas")).unwrap();
    fs::write(vault.path().join("note.md"), "# note ^anchor").unwrap();
    fs::write(vault.path().join(".notes-app/schemas/a.json"), "{}").unwrap();
    fs::write(vault.path().join(".notes-app/hidden.md"), "app metadata").unwrap();
    let export = tempfile::tempdir().unwrap();
    export_obsidian(vault.path(), export.path()).unwrap();
    assert!(export.path().join("note.md").exists());
    assert!(!export.path().join(".notes-app").exists());
    assert!(!export.path().join(".notes-app/hidden.md").exists());
    let backup_parent = tempfile::tempdir().unwrap();
    let backup = backup_parent.path().join("backup");
    let report = backup_workspace(vault.path(), &backup, BackupOptions::default()).unwrap();
    assert_eq!(report.files.len(), 1);
    assert!(backup.join("manifest.json").exists());
}

#[test]
fn backup_of_a_vault_without_app_data_is_an_empty_verified_backup() {
    let vault = tempfile::tempdir().unwrap();
    let parent = tempfile::tempdir().unwrap();
    let destination = parent.path().join("backup");
    let report = backup_workspace(vault.path(), &destination, BackupOptions::default()).unwrap();
    assert!(report.files.is_empty());
    assert!(destination.join("manifest.json").exists());
}

/// Everything about a tree that a read-only operation must leave alone.
fn snapshot(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in WalkDir::new(root).follow_links(false).sort_by_file_name() {
        let entry = entry.unwrap();
        let rel = rel_path(root, entry.path()).unwrap();
        let meta = fs::symlink_metadata(entry.path()).unwrap();
        let detail = if meta.file_type().is_symlink() {
            format!("link to {:?}", fs::read_link(entry.path()).unwrap())
        } else if meta.is_file() {
            format!(
                "{} {:?}",
                blake3::hash(&fs::read(entry.path()).unwrap()).to_hex(),
                meta.modified().unwrap()
            )
        } else {
            "dir".into()
        };
        out.push((rel, detail));
    }
    out
}

#[test]
fn import_and_export_leave_the_source_untouched() {
    let source = tempfile::tempdir().unwrap();
    fs::create_dir_all(source.path().join("Folder/.hidden")).unwrap();
    fs::create_dir_all(source.path().join(".obsidian")).unwrap();
    fs::write(source.path().join("a.md"), "# a ^anchor").unwrap();
    fs::write(source.path().join("Folder/b.md"), "b").unwrap();
    fs::write(source.path().join("Folder/.hidden/c.md"), "c").unwrap();
    fs::write(source.path().join(".obsidian/app.json"), "{}").unwrap();
    fs::write(source.path().join("image.png"), [0u8, 159, 146, 150]).unwrap();
    let before = snapshot(source.path());

    let imported = tempfile::tempdir().unwrap();
    let report = import_vault(source.path(), imported.path()).unwrap();
    assert!(report.skipped.is_empty() && report.mismatched.is_empty());
    assert_eq!(report.copied.len(), 5);
    assert_eq!(
        fs::read(imported.path().join("image.png")).unwrap(),
        [0u8, 159, 146, 150],
        "bytes that are not UTF-8 are copied exactly"
    );
    let exported = tempfile::tempdir().unwrap();
    let report = export_obsidian(source.path(), exported.path()).unwrap();
    assert_eq!(report.copied, ["Folder/b.md", "a.md"]);
    assert_eq!(
        fs::read_to_string(exported.path().join("a.md")).unwrap(),
        "# a ^anchor"
    );
    assert!(!exported.path().join("image.png").exists());
    assert!(!exported.path().join(".obsidian").exists());
    assert_eq!(snapshot(source.path()), before);
}

#[cfg(unix)]
#[test]
fn symlink_loops_and_links_leaving_the_vault_are_skipped_not_followed() {
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.md"), "outside the vault").unwrap();
    let source = tempfile::tempdir().unwrap();
    fs::create_dir(source.path().join("Folder")).unwrap();
    fs::write(source.path().join("Folder/in.md"), "inside").unwrap();
    symlink(source.path(), source.path().join("Folder/loop")).unwrap();
    symlink(outside.path(), source.path().join("escape")).unwrap();
    symlink(
        outside.path().join("secret.md"),
        source.path().join("secret.md"),
    )
    .unwrap();
    symlink(
        source.path().join("missing.md"),
        source.path().join("dangling.md"),
    )
    .unwrap();

    let destination = tempfile::tempdir().unwrap();
    let report = import_vault(source.path(), destination.path()).unwrap();
    assert_eq!(report.copied, ["Folder/in.md"]);
    let mut skipped = report
        .skipped
        .iter()
        .map(|item| item.path.as_str())
        .collect::<Vec<_>>();
    skipped.sort();
    assert_eq!(
        skipped,
        ["Folder/loop", "dangling.md", "escape", "secret.md"]
    );
    assert!(!destination.path().join("secret.md").exists());
    assert!(!destination.path().join("escape").exists());
    assert!(!destination.path().join("Folder/loop").exists());

    let exported = tempfile::tempdir().unwrap();
    let report = export_obsidian(source.path(), exported.path()).unwrap();
    assert_eq!(report.copied, ["Folder/in.md"]);
    assert!(!exported.path().join("secret.md").exists());
}

#[cfg(unix)]
#[test]
fn special_files_are_reported_as_skipped() {
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("a.md"), "a").unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(source.path().join("pipe"))
        .status()
        .is_ok_and(|status| status.success());
    if !made {
        return;
    }
    let destination = tempfile::tempdir().unwrap();
    let report = import_vault(source.path(), destination.path()).unwrap();
    assert_eq!(report.copied, ["a.md"]);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].path, "pipe");
}

#[test]
fn a_destination_that_contains_the_source_vault_is_refused() {
    let parent = tempfile::tempdir().unwrap();
    let source = parent.path().join("Alpha");
    // A folder named like the vault maps a copy from the parent back into the vault.
    fs::create_dir_all(source.join("Alpha")).unwrap();
    fs::write(source.join("Alpha/entry.md"), "x").unwrap();
    let before = snapshot(&source);
    assert!(import_vault(&source, parent.path()).is_err());
    assert!(export_obsidian(&source, parent.path()).is_err());
    assert_eq!(snapshot(&source), before);
}

#[test]
fn a_name_that_differs_only_by_case_is_a_collision_and_nothing_is_overwritten() {
    let source = tempfile::tempdir().unwrap();
    fs::create_dir(source.path().join("notes")).unwrap();
    fs::write(source.path().join("note.md"), "from the source").unwrap();
    fs::write(source.path().join("notes/x.md"), "inner").unwrap();
    let destination = tempfile::tempdir().unwrap();
    fs::write(destination.path().join("NOTE.md"), "already here").unwrap();
    fs::write(
        destination.path().join("Notes"),
        "a file with a folder's name",
    )
    .unwrap();

    let report = import_vault(source.path(), destination.path()).unwrap();
    assert_eq!(
        fs::read_to_string(destination.path().join("NOTE.md")).unwrap(),
        "already here"
    );
    assert_eq!(
        fs::read_to_string(destination.path().join("Notes")).unwrap(),
        "a file with a folder's name"
    );
    assert_eq!(
        fs::read_to_string(destination.path().join("note (imported 2).md")).unwrap(),
        "from the source"
    );
    assert_eq!(
        fs::read_to_string(destination.path().join("notes (imported 2)/x.md")).unwrap(),
        "inner"
    );
    assert_eq!(
        report.renamed,
        [
            ("note.md".to_string(), "note (imported 2).md".to_string()),
            ("notes".to_string(), "notes (imported 2)".to_string()),
        ]
    );
}

#[test]
fn a_copy_that_fails_verification_is_reported_and_not_left_behind() {
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("good.md"), "good").unwrap();
    fs::write(source.path().join("bad.md"), "bad").unwrap();
    let destination = tempfile::tempdir().unwrap();
    let report = import_vault_with(source.path(), destination.path(), &|installed| {
        if installed.file_name().is_some_and(|name| name == "bad.md") {
            fs::OpenOptions::new()
                .append(true)
                .open(installed)
                .and_then(|mut file| file.write_all(b" corrupted"))
                .unwrap();
        }
    })
    .unwrap();
    assert_eq!(report.copied, ["good.md"]);
    assert_eq!(report.mismatched, ["bad.md"]);
    assert!(!destination.path().join("bad.md").exists());
    assert_eq!(
        fs::read_to_string(source.path().join("bad.md")).unwrap(),
        "bad",
        "the source is never touched"
    );
}

#[test]
fn a_backup_that_fails_verification_is_an_error() {
    let vault = tempfile::tempdir().unwrap();
    fs::create_dir_all(vault.path().join(".notes-app/schemas")).unwrap();
    fs::write(vault.path().join(".notes-app/schemas/a.json"), "{}").unwrap();
    let parent = tempfile::tempdir().unwrap();
    let result = backup_workspace_with(
        vault.path(),
        &parent.path().join("backup"),
        BackupOptions::default(),
        None,
        &|installed| {
            fs::write(installed, "tampered").unwrap();
        },
    );
    assert!(
        matches!(result, Err(Error::Transfer(message)) if message.contains("verification failed"))
    );
}

#[test]
fn backup_options_choose_what_is_included_and_the_manifest_matches_the_files() {
    let vault = tempfile::tempdir().unwrap();
    for (path, text) in [
        ("schemas/a.schema.json", "{}"),
        ("schemas/.versions/h.json", "{}"),
        ("catalog/dev/00000000000000000001.json", "{}"),
        ("predicates.json", "{}"),
        ("tasks.json", "[]"),
        ("themes/t.tokens.json", "{}"),
        ("rules/r.toml", ""),
        ("views/v.json", "{}"),
        ("layouts/main.json", "{}"),
        ("keymap.json", "{}"),
        ("migrations/m.json", "{}"),
        ("contexts/c.json", "{}"),
        ("yrs/log", "y"),
        ("materializations/m", "m"),
        ("other/ignored", "x"),
    ] {
        let path = vault.path().join(".notes-app").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let parent = tempfile::tempdir().unwrap();
    let backup = parent.path().join("backup");
    let report = backup_workspace(
        vault.path(),
        &backup,
        BackupOptions {
            data_model: true,
            catalog: true,
            themes_and_rules: true,
            views: true,
            layouts_and_keymap: true,
            migrations_and_contexts: true,
            yrs_logs: false,
            drafts: false,
        },
    )
    .unwrap();
    let paths = report
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [
            ".notes-app/catalog/dev/00000000000000000001.json",
            ".notes-app/contexts/c.json",
            ".notes-app/keymap.json",
            ".notes-app/layouts/main.json",
            ".notes-app/migrations/m.json",
            ".notes-app/predicates.json",
            ".notes-app/rules/r.toml",
            ".notes-app/schemas/.versions/h.json",
            ".notes-app/schemas/a.schema.json",
            ".notes-app/tasks.json",
            ".notes-app/themes/t.tokens.json",
            ".notes-app/views/v.json",
        ]
    );
    let manifest = fs::read(backup.join("manifest.json")).unwrap();
    assert_eq!(
        report.manifest_blake3,
        blake3::hash(&manifest).to_hex().to_string()
    );
    let listed: Vec<ManifestEntry> = serde_json::from_slice(&manifest).unwrap();
    assert_eq!(listed, report.files);
    for entry in &listed {
        let bytes = fs::read(backup.join(&entry.path)).unwrap();
        assert_eq!(blake3::hash(&bytes).to_hex().to_string(), entry.blake3);
        assert_eq!(bytes.len() as u64, entry.size);
    }
    assert!(
        backup_workspace(vault.path(), &backup, BackupOptions::default()).is_err(),
        "a backup never goes into a folder that exists"
    );
}

#[test]
fn an_import_does_not_carry_the_source_vault_identity() {
    let source = tempfile::tempdir().unwrap();
    fs::create_dir_all(source.path().join(".notes-app")).unwrap();
    fs::write(
        source.path().join(".notes-app/vault.json"),
        r#"{"vault_id":"a1"}"#,
    )
    .unwrap();
    fs::write(source.path().join("entry.md"), "x").unwrap();
    let parent = tempfile::tempdir().unwrap();
    let destination = parent.path().join("copy");
    let report = import_vault(source.path(), &destination).unwrap();
    assert_eq!(report.copied, ["entry.md"]);
    assert_eq!(report.skipped[0].path, ".notes-app/vault.json");
    assert!(!destination.join(".notes-app/vault.json").exists());
}

#[test]
fn the_vault_identity_is_backed_up_whatever_the_options() {
    let vault = tempfile::tempdir().unwrap();
    fs::create_dir_all(vault.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        vault.path().join(".notes-app/vault.json"),
        r#"{"vault_id":"a1"}"#,
    )
    .unwrap();
    fs::write(vault.path().join(".notes-app/schemas/a.schema.json"), "{}").unwrap();
    let parent = tempfile::tempdir().unwrap();
    let report = backup_workspace(
        vault.path(),
        &parent.path().join("backup"),
        BackupOptions {
            data_model: false,
            catalog: false,
            themes_and_rules: false,
            views: false,
            layouts_and_keymap: false,
            migrations_and_contexts: false,
            yrs_logs: false,
            drafts: false,
        },
    )
    .unwrap();
    let paths = report
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(paths, [".notes-app/vault.json"]);
}

#[test]
fn default_workspace_backup_covers_every_declared_app_data_area() {
    let vault = tempfile::tempdir().unwrap();
    for path in [
        "schemas/a.json",
        "predicates.json",
        "tasks.json",
        "catalog/device/00000000000000000001.json",
        "themes/a.tokens.json",
        "rules/a.toml",
        "views/a.json",
        "layouts/a.json",
        "keymap.json",
        "migrations/a.json",
        "contexts/a.json",
        "materializations/a.json",
        "yrs/a.log",
        "extensions/a/manifest.json",
    ] {
        let full = vault.path().join(".notes-app").join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, "data").unwrap();
    }
    let parent = tempfile::tempdir().unwrap();
    let report = backup_workspace(
        vault.path(),
        &parent.path().join("backup"),
        BackupOptions::default(),
    )
    .unwrap();
    assert_eq!(report.files.len(), 14);
}

#[test]
fn draft_snapshot_is_off_by_default_listed_with_the_vault_and_verified() {
    let vault = tempfile::tempdir().unwrap();
    fs::create_dir_all(vault.path().join(".notes-app/schemas")).unwrap();
    fs::write(vault.path().join(".notes-app/schemas/a.json"), "{}").unwrap();
    let app_data = tempfile::tempdir().unwrap();
    let drafts = app_data.path().join("vault.drafts.sqlite");
    let connection = rusqlite::Connection::open(&drafts).unwrap();
    connection
        .execute_batch(
            "PRAGMA journal_mode=WAL;
                 CREATE TABLE drafts(path TEXT PRIMARY KEY, text TEXT NOT NULL);
                 INSERT INTO drafts VALUES('A.md','unsaved');",
        )
        .unwrap();
    fs::write(app_data.path().join("sync.json"), "{}").unwrap();
    let source = DraftSource {
        path: &drafts,
        vault_identity: "vault-key",
    };

    let parent = tempfile::tempdir().unwrap();
    let default = backup_workspace_with_drafts(
        vault.path(),
        &parent.path().join("default"),
        BackupOptions::default(),
        Some(source),
    )
    .unwrap();
    assert!(!default.files.iter().any(|f| f.path == DRAFT_BACKUP_PATH));
    assert!(find_draft_backup(&parent.path().join("default")).is_err());

    let backup = parent.path().join("with-drafts");
    let report = backup_workspace_with_drafts(
        vault.path(),
        &backup,
        BackupOptions {
            drafts: true,
            ..BackupOptions::default()
        },
        Some(source),
    )
    .unwrap();
    let entry = report
        .files
        .iter()
        .find(|f| f.path == DRAFT_BACKUP_PATH)
        .unwrap();
    assert_eq!(entry.vault_identity.as_deref(), Some("vault-key"));
    assert!(
        report
            .files
            .iter()
            .all(|f| !f.path.ends_with("sync.json") && !f.path.ends_with(".sqlite-wal"))
    );
    // The snapshot is a complete database, readable on its own.
    let found = find_draft_backup(&backup).unwrap();
    assert_eq!(found.vault_identity, "vault-key");
    let copy = rusqlite::Connection::open(&found.path).unwrap();
    let text: String = copy
        .query_row("SELECT text FROM drafts WHERE path='A.md'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(text, "unsaved");

    assert!(
        backup_workspace_with_drafts(
            vault.path(),
            &parent.path().join("missing"),
            BackupOptions {
                drafts: true,
                ..BackupOptions::default()
            },
            None,
        )
        .is_err()
    );
}
