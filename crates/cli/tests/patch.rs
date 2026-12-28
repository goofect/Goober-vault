use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use notes_core::{Revision, SourceEdit, VaultSession};
use rusqlite::Connection;

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "notes-cli-patch-{}-{unique}-{}",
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

fn invoke_patch(
    vault: &Path,
    data_dir: &Path,
    revision: &str,
    value: &str,
    replace: Option<&str>,
) -> Output {
    invoke_patch_mode(
        vault,
        data_dir,
        revision,
        "file",
        Some("parent"),
        Some(value),
        None,
        replace,
    )
}

#[allow(clippy::too_many_arguments)]
fn invoke_patch_mode(
    vault: &Path,
    data_dir: &Path,
    revision: &str,
    scope: &str,
    key: Option<&str>,
    value: Option<&str>,
    operation: Option<&str>,
    replace: Option<&str>,
) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_notes"));
    command
        .arg("patch")
        .arg(vault)
        .arg("Alpha.md")
        .arg("--data-dir")
        .arg(data_dir)
        .arg("--scope")
        .arg(scope)
        .arg("--rev")
        .arg(revision);
    if let Some(key) = key {
        command.arg("--key").arg(key);
    }
    if let Some(value) = value {
        command.arg("--value").arg(value);
    }
    if let Some(operation) = operation {
        command.arg(format!("--{operation}"));
    }
    if let Some(replace) = replace {
        command.arg("--replace").arg(replace);
    }
    command.output().unwrap()
}

#[test]
fn cardinality_one_confirmation_does_not_print_the_existing_value_as_a_shell_argument() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    fs::write(
        vault_path.join(".notes-app/predicates.json"),
        r#"{"parent":{"cardinality":"one"}}"#,
    )
    .unwrap();
    let prior = "$(touch /tmp/notes-cli-patch-pwned)";
    let source = format!("---\nparent: {prior:?}\n---\nEntry.\n");
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, &source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;

    let confirmation = invoke_patch(&vault_path, &data_dir, &revision, "replacement", None);

    let stderr = String::from_utf8_lossy(&confirmation.stderr);
    assert_eq!(confirmation.status.code(), Some(1));
    assert!(stderr.contains("confirmation required"));
    assert!(stderr.contains("--replace"));
    assert!(
        !stderr.contains(prior),
        "untrusted current value was printed"
    );
    assert_eq!(fs::read_to_string(&note_path).unwrap(), source);
}

#[test]
fn patch_removes_a_property_through_the_revision_checked_core_path() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let source = "\u{feff}---\r\nparent: before\r\nother: keep\r\n---\r\nEntry.\r\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;

    let removed = invoke_patch_mode(
        &vault_path,
        &data_dir,
        &revision,
        "file",
        Some("parent"),
        None,
        Some("remove"),
        None,
    );

    assert_eq!(
        removed.status.code(),
        Some(0),
        "patch failed: {}",
        String::from_utf8_lossy(&removed.stderr)
    );
    assert_eq!(
        fs::read_to_string(&note_path).unwrap(),
        "\u{feff}---\r\nother: keep\r\n---\r\nEntry.\r\n"
    );

    let left = fs::read(&note_path).unwrap();
    let added = invoke_patch_mode(
        &vault_path,
        &data_dir,
        &Revision::of(&left, None).hash,
        "file",
        Some("parent"),
        Some("after"),
        None,
        None,
    );
    assert_eq!(
        added.status.code(),
        Some(0),
        "patch failed: {}",
        String::from_utf8_lossy(&added.stderr)
    );
    assert_eq!(
        fs::read_to_string(&note_path).unwrap(),
        "\u{feff}---\r\nother: keep\r\nparent: after\r\n---\r\nEntry.\r\n"
    );
}

#[test]
fn patch_toggles_a_task_through_the_revision_checked_core_path() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let source = "- [ ] Entry task.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let session = VaultSession::open(&vault_path, &data_dir, |_| {}).unwrap();
    let block_id = session
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.kind == "task")
        .expect("task block is indexed")
        .block
        .block_id;
    drop(session);
    let revision = Revision::of(source.as_bytes(), None).hash;

    let toggled = invoke_patch_mode(
        &vault_path,
        &data_dir,
        &revision,
        &block_id,
        None,
        None,
        Some("toggle-task"),
        None,
    );

    assert_eq!(
        toggled.status.code(),
        Some(0),
        "patch failed: {}",
        String::from_utf8_lossy(&toggled.stderr)
    );
    assert_eq!(
        fs::read_to_string(&note_path).unwrap(),
        "- [x] Entry task.\n"
    );
}

#[test]
fn patch_adds_a_property_to_a_stable_block_scope() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let source = "Entry paragraph.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let session = VaultSession::open(&vault_path, &data_dir, |_| {}).unwrap();
    let block_id = session
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.kind == "paragraph")
        .expect("paragraph block is indexed")
        .block
        .block_id;
    drop(session);
    let revision = Revision::of(source.as_bytes(), None).hash;

    let saved = invoke_patch_mode(
        &vault_path,
        &data_dir,
        &revision,
        &block_id,
        Some("status"),
        Some("ready"),
        None,
        None,
    );

    assert_eq!(
        saved.status.code(),
        Some(0),
        "patch failed: {}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert_eq!(
        fs::read_to_string(&note_path).unwrap(),
        "Entry paragraph.\nstatus:: ready\n"
    );
}

#[test]
fn patch_requires_replace_confirmation_and_stale_revisions_exit_two() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    fs::write(
        vault_path.join(".notes-app/predicates.json"),
        r#"{"parent":{"cardinality":"one"}}"#,
    )
    .unwrap();
    let source = "---\nparent: \"[[Beta]]\" # keep this comment\n---\nA neutral entry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;

    let confirmation = invoke_patch(&vault_path, &data_dir, &revision, "[[Gamma]]", None);
    assert_eq!(confirmation.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&confirmation.stderr).contains("confirmation required"));
    assert_eq!(fs::read_to_string(&note_path).unwrap(), source);

    let stale_confirmation = invoke_patch(
        &vault_path,
        &data_dir,
        &revision,
        "[[Gamma]]",
        Some("[[Alpha]]"),
    );
    assert_eq!(
        stale_confirmation.status.code(),
        Some(2),
        "stale replace value must use conflict exit code 2"
    );
    assert_eq!(fs::read_to_string(&note_path).unwrap(), source);

    let saved = invoke_patch(
        &vault_path,
        &data_dir,
        &revision,
        "[[Gamma]]",
        Some("[[Beta]]"),
    );
    assert_eq!(
        saved.status.code(),
        Some(0),
        "patch failed: {}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let after_save = fs::read_to_string(&note_path).unwrap();
    assert!(after_save.contains("[[Gamma]]"));
    assert!(after_save.contains("# keep this comment"));

    let conflict = invoke_patch(
        &vault_path,
        &data_dir,
        &revision,
        "[[Delta]]",
        Some("[[Gamma]]"),
    );
    assert_eq!(
        conflict.status.code(),
        Some(2),
        "stale revision must use conflict exit code 2; stderr: {}",
        String::from_utf8_lossy(&conflict.stderr)
    );
    assert_eq!(fs::read_to_string(&note_path).unwrap(), after_save);
}

#[test]
fn patch_refuses_a_saved_draft_without_changing_the_note_or_draft_store() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    let source = "---\nparent: before\n---\nEntry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    fs::write(
        vault_path.join(".notes-app/vault.json"),
        "{\"vault_id\":\"fixture-vault\"}\n",
    )
    .unwrap();
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;
    let drafts_path = data_dir.join("vaults/fixture-vault").join("drafts.sqlite");
    fs::create_dir_all(drafts_path.parent().unwrap()).unwrap();
    let connection = Connection::open(&drafts_path).unwrap();
    connection
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE drafts (
               path TEXT PRIMARY KEY NOT NULL,
               text TEXT NOT NULL,
               updated_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             INSERT INTO drafts(path, text) VALUES('Alpha.md', 'unsaved text');",
        )
        .unwrap();
    let drafts_before = fs::read(&drafts_path).unwrap();

    let refused = invoke_patch(&vault_path, &data_dir, &revision, "after", None);

    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.contains("note_has_unsaved_draft"),
        "stderr: {stderr}"
    );
    assert_eq!(fs::read(&note_path).unwrap(), source.as_bytes());
    assert_eq!(fs::read(&drafts_path).unwrap(), drafts_before);
    assert_eq!(
        connection
            .query_row("SELECT text FROM drafts WHERE path='Alpha.md'", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap(),
        "unsaved text"
    );
    assert!(!data_dir.join("vaults/fixture-vault/note-locks").exists());
    assert!(
        !data_dir
            .join("vaults/fixture-vault/device.json.lock")
            .exists()
    );
}

#[test]
fn patch_without_a_draft_database_does_not_create_one() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    fs::write(
        vault_path.join(".notes-app/vault.json"),
        "{\"vault_id\":\"fixture-vault\"}\n",
    )
    .unwrap();
    let source = "---\nparent: before\n---\nEntry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;
    let store_dir = data_dir.join("vaults/fixture-vault");
    let drafts_path = store_dir.join("drafts.sqlite");
    fs::create_dir_all(&store_dir).unwrap();

    let saved = invoke_patch(&vault_path, &data_dir, &revision, "after", None);

    assert_eq!(
        saved.status.code(),
        Some(0),
        "patch failed: {}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert!(
        fs::read_to_string(note_path)
            .unwrap()
            .contains("parent: after")
    );
    assert!(!drafts_path.exists());
}

#[test]
fn patch_fails_closed_on_an_unreadable_draft_database() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    fs::write(
        vault_path.join(".notes-app/vault.json"),
        "{\"vault_id\":\"fixture-vault\"}\n",
    )
    .unwrap();
    let source = "---\nparent: before\n---\nEntry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;
    let drafts_path = data_dir.join("vaults/fixture-vault").join("drafts.sqlite");
    fs::create_dir_all(drafts_path.parent().unwrap()).unwrap();
    let invalid_database = b"not a SQLite database";
    fs::write(&drafts_path, invalid_database).unwrap();

    let refused = invoke_patch(&vault_path, &data_dir, &revision, "after", None);

    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.contains("could not read draft store"),
        "stderr: {stderr}"
    );
    assert_eq!(fs::read(&note_path).unwrap(), source.as_bytes());
    assert_eq!(fs::read(&drafts_path).unwrap(), invalid_database);
    assert!(!drafts_path.parent().unwrap().join("device.json").exists());
}

#[test]
fn stale_revision_conflicts_exit_two_for_remove_and_task_toggle() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let source = "---\nparent: before\n---\n- [ ] Entry task.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;
    let session = VaultSession::open(&vault_path, &data_dir, |_| {}).unwrap();
    let task_id = session
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.kind == "task")
        .expect("task block is indexed")
        .block
        .block_id;
    drop(session);
    let current = "---\nparent: after\n---\n- [ ] Entry task.\n";
    fs::write(&note_path, current).unwrap();

    let removed = invoke_patch_mode(
        &vault_path,
        &data_dir,
        &revision,
        "file",
        Some("parent"),
        None,
        Some("remove"),
        None,
    );
    let toggled = invoke_patch_mode(
        &vault_path,
        &data_dir,
        &revision,
        &task_id,
        None,
        None,
        Some("toggle-task"),
        None,
    );

    assert_eq!(
        removed.status.code(),
        Some(2),
        "stale remove must use conflict exit code 2; stderr: {}",
        String::from_utf8_lossy(&removed.stderr)
    );
    assert_eq!(
        toggled.status.code(),
        Some(2),
        "stale task toggle must use conflict exit code 2; stderr: {}",
        String::from_utf8_lossy(&toggled.stderr)
    );
    assert_eq!(fs::read_to_string(&note_path).unwrap(), current);
}

#[test]
fn patch_rejects_app_stored_schema_properties_without_changing_markdown() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app/schemas")).unwrap();
    fs::write(
        vault_path.join(".notes-app/schemas/item.schema.json"),
        r#"{
          "$id":"item",
          "x-notes":{"match":[{"property":"kind","equals":"item"}]},
          "properties":{"state":{"type":"string","x-notes":{"storage":"app"}}}
        }"#,
    )
    .unwrap();
    let source = "---\nkind: item\n---\nEntry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;

    let rejected = invoke_patch_mode(
        &vault_path,
        &data_dir,
        &revision,
        "file",
        Some("state"),
        Some("ready"),
        None,
        None,
    );

    assert_eq!(
        rejected.status.code(),
        Some(1),
        "app-stored properties must not be written into Markdown; stderr: {}",
        String::from_utf8_lossy(&rejected.stderr)
    );
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("uses app storage"));
    assert_eq!(fs::read_to_string(&note_path).unwrap(), source);
}

#[test]
fn dirty_desktop_note_uses_revision_conflict_after_a_cli_patch() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let source = "---\nparent: before\n---\nEntry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None);
    let desktop = VaultSession::open(&vault_path, &data_dir, |_| {}).unwrap();
    desktop
        .live_open("desktop:Alpha.md", "Alpha.md", None, 1)
        .unwrap();
    desktop
        .live_edit(
            "desktop:Alpha.md",
            2,
            &[vec![SourceEdit {
                from: source.encode_utf16().count() as u32,
                to: source.encode_utf16().count() as u32,
                insert: "Unsaved.\n".into(),
            }]],
        )
        .unwrap();

    assert_eq!(
        invoke_patch(&vault_path, &data_dir, &revision.hash, "after", None)
            .status
            .code(),
        Some(0),
        "a dirty editor without a persisted draft is protected by its revision"
    );
    let cli_saved = fs::read_to_string(&note_path).unwrap();
    assert!(cli_saved.contains("parent: after"));
    let editor_save = desktop
        .save_note("Alpha.md", &format!("{source}Unsaved.\n"), &revision)
        .unwrap();
    assert!(matches!(
        editor_save,
        notes_core::SaveOutcome::Conflict { .. }
    ));
    assert!(
        fs::read_to_string(&note_path)
            .unwrap()
            .contains("parent: after"),
        "the editor's stale revision must not overwrite the CLI patch"
    );
    assert!(!desktop.store_dir().unwrap().join("note-locks").exists());
}

#[test]
fn patch_adds_a_missing_property_to_an_empty_note_with_an_empty_value() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, []).unwrap();
    let revision = Revision::of(&[], None).hash;

    let saved = invoke_patch(&vault_path, &data_dir, &revision, "", None);

    assert_eq!(
        saved.status.code(),
        Some(0),
        "patch failed: {}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert_eq!(fs::read(&note_path).unwrap(), b"---\nparent: \"\"\n---\n");
}

#[test]
fn patch_rejects_revision_hashes_outside_the_64_hex_byte_limit_without_writing() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let source = "---\nparent: before\n---\nEntry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();

    for invalid_revision in [
        String::new(),
        "a".repeat(63),
        "a".repeat(65),
        format!("{}g", "a".repeat(63)),
    ] {
        let rejected = invoke_patch(&vault_path, &data_dir, &invalid_revision, "after", None);
        assert_eq!(
            rejected.status.code(),
            Some(1),
            "invalid revision {invalid_revision:?} was accepted"
        );
        assert!(String::from_utf8_lossy(&rejected.stderr).contains("64-character BLAKE3 hash"));
        assert_eq!(fs::read_to_string(&note_path).unwrap(), source);
    }
}

#[test]
fn patch_preserves_bom_crlf_and_unicode_bytes() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    fs::write(
        vault_path.join(".notes-app/predicates.json"),
        r#"{"parent":{"cardinality":"one"}}"#,
    )
    .unwrap();
    let source = "\u{feff}---\r\nparent: \"[[Beta]]\" # keep λ\r\n---\r\n🧭 Unicode note.\r\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source.as_bytes()).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;

    let saved = invoke_patch(
        &vault_path,
        &data_dir,
        &revision,
        "[[雪]]",
        Some("[[Beta]]"),
    );

    assert_eq!(
        saved.status.code(),
        Some(0),
        "patch failed: {}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert_eq!(
        fs::read(&note_path).unwrap(),
        source.replace("[[Beta]]", "[[雪]]").as_bytes()
    );
}

#[test]
fn missing_note_is_an_input_error_and_is_not_created() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let revision = Revision::of(b"", None).hash;

    let missing = invoke_patch(&vault_path, &data_dir, &revision, "[[Beta]]", None);

    assert_eq!(missing.status.code(), Some(1));
    assert!(!vault_path.join("Alpha.md").exists());
}

#[cfg(unix)]
#[test]
fn unreadable_note_is_an_input_error_and_is_left_untouched() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let source = "---\nparent: \"[[Beta]]\"\n---\nEntry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    fs::set_permissions(&note_path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&note_path).is_ok() {
        fs::set_permissions(&note_path, fs::Permissions::from_mode(0o644)).unwrap();
        return;
    }
    let revision = Revision::of(source.as_bytes(), None).hash;

    let unreadable = invoke_patch(&vault_path, &data_dir, &revision, "[[Gamma]]", None);

    fs::set_permissions(&note_path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(unreadable.status.code(), Some(1));
    assert_eq!(fs::read(&note_path).unwrap(), source.as_bytes());
}

#[test]
fn invalid_utf8_note_is_read_only_to_the_patch_command() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let note_path = vault_path.join("Alpha.md");
    let source = b"---\nparent: value\n---\n\xff\n";
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source, None).hash;

    let invalid = invoke_patch(&vault_path, &data_dir, &revision, "[[Beta]]", None);

    assert_eq!(invalid.status.code(), Some(1));
    assert_eq!(fs::read(&note_path).unwrap(), source);
}

#[test]
fn invalid_schema_and_predicate_declarations_do_not_block_a_valid_revision_checked_patch() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    let schema_dir = vault_path.join(".notes-app/schemas");
    fs::create_dir_all(&schema_dir).unwrap();
    let invalid_schema = schema_dir.join("invalid.schema.json");
    let invalid_schema_bytes = b"{ invalid";
    fs::write(&invalid_schema, invalid_schema_bytes).unwrap();
    let invalid_predicates = vault_path.join(".notes-app/predicates.json");
    let invalid_predicate_bytes = b"{ invalid";
    fs::write(&invalid_predicates, invalid_predicate_bytes).unwrap();
    let source = "---\nparent: before\n---\nEntry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;

    let saved = invoke_patch(&vault_path, &data_dir, &revision, "after", None);

    assert_eq!(
        saved.status.code(),
        Some(0),
        "patch failed: {}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert!(
        fs::read_to_string(&note_path)
            .unwrap()
            .contains("parent: after")
    );
    assert_eq!(fs::read(invalid_schema).unwrap(), invalid_schema_bytes);
    assert_eq!(
        fs::read(invalid_predicates).unwrap(),
        invalid_predicate_bytes
    );
}

#[test]
fn racing_patch_commands_with_one_revision_produce_one_save_and_one_conflict() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    let source = "---\nparent: initial\n---\nEntry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;
    let start = std::sync::Arc::new(std::sync::Barrier::new(3));

    let first = {
        let vault = vault_path.clone();
        let data = data_dir.clone();
        let revision = revision.clone();
        let start = start.clone();
        std::thread::spawn(move || {
            start.wait();
            invoke_patch(&vault, &data, &revision, "[[Beta]]", None)
        })
    };
    let second = {
        let vault = vault_path.clone();
        let data = data_dir.clone();
        let revision = revision.clone();
        let start = start.clone();
        std::thread::spawn(move || {
            start.wait();
            invoke_patch(&vault, &data, &revision, "[[Gamma]]", None)
        })
    };
    start.wait();
    let first = first.join().unwrap();
    let second = second.join().unwrap();
    let codes = [first.status.code(), second.status.code()];

    let outputs = [&first, &second];
    let errors = outputs.map(|output| String::from_utf8_lossy(&output.stderr).into_owned());
    assert_eq!(
        codes.iter().filter(|code| **code == Some(0)).count(),
        1,
        "{codes:?}; stderr: {errors:?}"
    );
    assert_eq!(
        codes.iter().filter(|code| **code == Some(2)).count(),
        1,
        "{codes:?}; stderr: {errors:?}"
    );
    let saved = fs::read_to_string(&note_path).unwrap();
    assert!(saved.contains("[[Beta]]") ^ saved.contains("[[Gamma]]"));
    let identity: serde_json::Value =
        serde_json::from_slice(&fs::read(vault_path.join(".notes-app/vault.json")).unwrap())
            .unwrap();
    let store_dir = data_dir
        .join("vaults")
        .join(identity["vault_id"].as_str().unwrap());
    assert!(!store_dir.join("note-locks").exists());
    assert!(!store_dir.join("device.json.lock").exists());
}
