use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use notes_core::{Revision, SourceEdit, VaultSession};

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
    let source = "---\nparent: before\nother: keep\n---\nEntry.\n";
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
        "---\nother: keep\n---\nEntry.\n"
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
fn dirty_desktop_note_conflicts_with_cli_patch_and_close_releases_the_lock() {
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

    let conflict = invoke_patch(&vault_path, &data_dir, &revision.hash, "after", None);

    assert_eq!(
        conflict.status.code(),
        Some(2),
        "a dirty open note must exit as a revision conflict; stderr: {}",
        String::from_utf8_lossy(&conflict.stderr)
    );
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("conflict"));
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("the patch was not applied"));
    assert_eq!(fs::read_to_string(&note_path).unwrap(), source);

    desktop.live_close("desktop:Alpha.md");
    let after_close = invoke_patch(&vault_path, &data_dir, &revision.hash, "after", None);
    assert_eq!(
        after_close.status.code(),
        Some(0),
        "closing the note must release its lock; stderr: {}",
        String::from_utf8_lossy(&after_close.stderr)
    );
    assert!(
        fs::read_to_string(&note_path)
            .unwrap()
            .contains("parent: after")
    );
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
}
