use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use notes_core::catalog::Catalog;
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
            "notes-cli-migrations-{}-{unique}-{}",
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

fn copy_directory(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_directory(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

fn arg(value: impl Into<OsString>) -> OsString {
    value.into()
}

fn invoke(args: &[OsString]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(args)
        .arg("--json")
        .output()
        .unwrap()
}

fn json(output: &Output) -> serde_json::Value {
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "stdout was not one JSON value: {error}: {:?}",
            output.stdout
        )
    });
    let mut stable_bytes = serde_json::to_vec(&value).unwrap();
    stable_bytes.push(b'\n');
    assert_eq!(
        output.stdout, stable_bytes,
        "JSON was not compact and stable"
    );
    value
}

#[cfg(unix)]
fn run_as_unprivileged(command: &mut Command, temp: &TestDirectory) {
    use std::os::unix::{fs::MetadataExt, process::CommandExt};

    if fs::metadata(temp.path()).unwrap().uid() == 0 {
        command.uid(65_534);
    }
}

fn find_migration_journal(data_dir: &Path, migration_id: &str) -> Option<PathBuf> {
    let stores = fs::read_dir(data_dir.join("vaults")).ok()?;
    for store in stores.flatten() {
        let path = store
            .path()
            .join("migration-journals")
            .join(format!("{migration_id}.json"));
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn wait_for_migration_journal(child: &mut Child, data_dir: &Path, migration_id: &str) -> PathBuf {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(path) = find_migration_journal(data_dir, migration_id) {
            return path;
        }
        if let Some(status) = child.try_wait().unwrap() {
            panic!("migration exited before writing its journal: {status}");
        }
        thread::sleep(Duration::from_millis(1));
    }
    let _ = child.kill();
    panic!("migration did not write its journal before the deadline");
}

#[test]
fn migration_plan_is_stable_and_apply_changes_notes_and_predicates_once() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::write(
        vault.join("Alpha.md"),
        "---\nowner: Alpha\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/predicates.json"),
        b"{\n  \"owner\": { \"cardinality\": \"one\" }\n}\n",
    )
    .unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(
        vault.join(".notes-app/schemas/entry.schema.json"),
        br#"{"$id":"entry","properties":{"owner":{"type":"string","x-notes":{"storage":"markdown"}}}}"#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/rename-owner.json"),
        br#"{"id":"rename-owner","steps":[{"rename_predicate":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();

    let plan_args = vec![
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("rename-owner"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ];
    let first_plan = invoke(&plan_args);
    assert_eq!(
        first_plan.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&first_plan.stderr)
    );
    let second_plan = invoke(&plan_args);
    assert_eq!(
        second_plan.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&second_plan.stderr)
    );
    assert_eq!(first_plan.stdout, second_plan.stdout);
    let plan = json(&first_plan);
    assert_eq!(plan["status"], "planned");
    assert!(
        plan["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == "Alpha.md")
    );
    assert!(
        plan["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == ".notes-app/predicates.json")
    );
    assert!(
        plan["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == ".notes-app/schemas/entry.schema.json")
    );
    assert_eq!(
        fs::read(vault.join("Alpha.md")).unwrap(),
        b"---\nowner: Alpha\n---\nA neutral entry.\n"
    );
    assert_eq!(
        fs::read(vault.join(".notes-app/predicates.json")).unwrap(),
        b"{\n  \"owner\": { \"cardinality\": \"one\" }\n}\n"
    );

    let mut apply_args = plan_args.clone();
    apply_args.push(arg("--apply"));
    let applied = invoke(&apply_args);
    assert_eq!(
        applied.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&applied.stdout),
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(json(&applied)["status"], "applied");
    assert_eq!(
        fs::read(vault.join("Alpha.md")).unwrap(),
        b"---\ngroup: Alpha\n---\nA neutral entry.\n"
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(vault.join(".notes-app/predicates.json")).unwrap()
        )
        .unwrap()["group"]["cardinality"],
        "one"
    );
    let schema: serde_json::Value = serde_json::from_slice(
        &fs::read(vault.join(".notes-app/schemas/entry.schema.json")).unwrap(),
    )
    .unwrap();
    assert!(schema["properties"].get("owner").is_none());
    assert_eq!(schema["properties"]["group"]["type"], "string");

    let repeated = invoke(&apply_args);
    assert_eq!(
        repeated.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&repeated.stderr)
    );
    assert_eq!(json(&repeated)["status"], "already_applied");
    let catalog = Catalog::open_read_only(&vault).unwrap();
    assert_eq!(
        catalog
            .events()
            .iter()
            .filter(|event| event.kind == "migration.apply")
            .count(),
        1
    );
}

#[test]
fn concurrent_apply_processes_record_one_migration_result() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::write(
        vault.join("Alpha.md"),
        "---\nowner: Alpha\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/rename-owner.json"),
        br#"{"id":"rename-owner","steps":[{"rename_predicate":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();
    let args = [
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("rename-owner"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
        arg("--apply"),
        arg("--json"),
    ];
    let first = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let second = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let first = first.wait_with_output().unwrap();
    let second = second.wait_with_output().unwrap();
    let first_report = json(&first);
    let second_report = json(&second);
    for output in [&first, &second] {
        assert_eq!(
            output.status.code(),
            Some(0),
            "stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    for status in [
        first_report["status"].as_str(),
        second_report["status"].as_str(),
    ] {
        assert!(matches!(status, Some("applied" | "already_applied")));
    }
    assert_eq!(
        fs::read(vault.join("Alpha.md")).unwrap(),
        b"---\ngroup: Alpha\n---\nA neutral entry.\n"
    );
    let catalog = Catalog::open_read_only(&vault).unwrap();
    assert_eq!(
        catalog
            .events()
            .iter()
            .filter(|event| event.kind == "migration.apply")
            .count(),
        1
    );
}

#[test]
fn change_storage_moves_values_through_the_catalog_and_keeps_a_dry_run_read_only() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(
        vault.join("Alpha.md"),
        "---\nstatus: active\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/schemas/entry.schema.json"),
        br#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{"status":{"type":"string","x-notes":{"storage":"markdown"}}}}"#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/move-status.json"),
        br#"{"id":"move-status","steps":[{"change_storage":{"field":"status","from":"markdown","to":"app"}}]}"#,
    )
    .unwrap();
    let args = vec![
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("move-status"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ];

    let plan = invoke(&args);
    assert_eq!(
        plan.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let plan = json(&plan);
    assert_eq!(plan["status"], "planned");
    assert_eq!(plan["catalog_changes"][0]["operation"], "set");
    assert_eq!(
        fs::read(vault.join("Alpha.md")).unwrap(),
        b"---\nstatus: active\n---\nA neutral entry.\n"
    );
    assert!(!app_data.exists(), "dry run created device-local state");

    let mut apply_args = args;
    apply_args.push(arg("--apply"));
    let applied = invoke(&apply_args);
    assert_eq!(
        applied.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&applied.stdout),
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(json(&applied)["status"], "applied");
    assert_eq!(
        fs::read(vault.join("Alpha.md")).unwrap(),
        b"---\n---\nA neutral entry.\n"
    );
    let identity: serde_json::Value =
        serde_json::from_slice(&fs::read(vault.join(".notes-app/vault.json")).unwrap()).unwrap();
    let store = app_data
        .join("vaults")
        .join(identity["vault_id"].as_str().unwrap());
    let catalog = Catalog::open_read_only(&vault).unwrap();
    let note = catalog.note_identity_for_path("Alpha.md").unwrap();
    assert_eq!(
        catalog.app_property(&note.id, "status").value,
        Some(serde_json::json!("active"))
    );
    let schema: serde_json::Value = serde_json::from_slice(
        &fs::read(vault.join(".notes-app/schemas/entry.schema.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(schema["properties"]["status"]["x-notes"]["storage"], "app");
    assert!(store.join("device.json").is_file());
}

#[test]
fn change_storage_moves_app_values_to_markdown_and_retires_the_catalog_value() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(vault.join("Alpha.md"), "A neutral entry.\n").unwrap();
    fs::write(
        vault.join(".notes-app/schemas/entry.schema.json"),
        br#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{"status":{"type":"string","x-notes":{"storage":"app"}}}}"#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/move-status.json"),
        br#"{"id":"move-status","steps":[{"change_storage":{"field":"status","from":"app","to":"markdown"}}]}"#,
    )
    .unwrap();
    fs::create_dir_all(&app_data).unwrap();
    let catalog = Catalog::open(&vault, &app_data.join("seed-device.json")).unwrap();
    let note_id = catalog.ensure_note_identity("Alpha.md").unwrap();
    catalog
        .set_app_property(&note_id, "status", serde_json::json!("active"), &[])
        .unwrap();
    let seed_device = fs::read(app_data.join("seed-device.json")).unwrap();
    let args = vec![
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("move-status"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ];

    let plan = invoke(&args);
    assert_eq!(
        plan.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let plan = json(&plan);
    assert_eq!(plan["status"], "planned");
    assert_eq!(plan["catalog_changes"][0]["operation"], "retire");
    assert_eq!(
        fs::read(vault.join("Alpha.md")).unwrap(),
        b"A neutral entry.\n"
    );
    assert_eq!(
        fs::read(app_data.join("seed-device.json")).unwrap(),
        seed_device
    );

    let mut apply_args = args;
    apply_args.push(arg("--apply"));
    let applied = invoke(&apply_args);
    assert_eq!(
        applied.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(json(&applied)["status"], "applied");
    assert_eq!(
        fs::read(vault.join("Alpha.md")).unwrap(),
        b"---\nstatus: active\n---\nA neutral entry.\n"
    );
    let catalog = Catalog::open_read_only(&vault).unwrap();
    let state = catalog.app_property(&note_id, "status");
    assert!(!state.present);
    assert_eq!(state.value, None);
}

#[test]
fn change_storage_matches_schema_fields_without_case_sensitivity() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(
        vault.join("Alpha.md"),
        "---\nstatus: active\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/schemas/entry.schema.json"),
        br#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{"Status":{"type":"string","x-notes":{"storage":"markdown"}}}}"#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/move-status.json"),
        br#"{"id":"move-status","steps":[{"change_storage":{"field":"status","from":"markdown","to":"app"}}]}"#,
    )
    .unwrap();
    let output = invoke(&[
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("move-status"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
        arg("--apply"),
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report = json(&output);
    assert_eq!(report["status"], "applied");
    let schema: serde_json::Value = serde_json::from_slice(
        &fs::read(vault.join(".notes-app/schemas/entry.schema.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(schema["properties"]["Status"]["x-notes"]["storage"], "app");
    assert_eq!(
        fs::read(vault.join("Alpha.md")).unwrap(),
        b"---\n---\nA neutral entry.\n"
    );
}

#[test]
fn partial_migration_reports_a_dirty_note_and_exits_two() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let source = "---\nowner: Alpha\n---\nA neutral entry.\n";
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::write(
        vault.join(".notes-app/vault.json"),
        "{\"vault_id\":\"fixture-vault\"}\n",
    )
    .unwrap();
    fs::write(vault.join("Alpha.md"), source).unwrap();
    fs::write(
        vault.join(".notes-app/migrations/rename-owner.json"),
        br#"{"id":"rename-owner","steps":[{"rename_predicate":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();
    let drafts_path = app_data.join("vaults/fixture-vault/drafts.sqlite");
    fs::create_dir_all(drafts_path.parent().unwrap()).unwrap();
    let connection = Connection::open(&drafts_path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE drafts(path TEXT PRIMARY KEY, text TEXT NOT NULL, updated_at INTEGER NOT NULL);
             INSERT INTO drafts VALUES('Alpha.md', 'unsaved text', 1);",
        )
        .unwrap();
    drop(connection);
    let args = vec![
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("rename-owner"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ];

    let plan = invoke(&args);
    assert_eq!(
        plan.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    assert_eq!(json(&plan)["skipped"][0]["reason"], "dirty_open_note");
    assert!(json(&plan)["files"].as_array().unwrap().is_empty());
    assert_eq!(fs::read(vault.join("Alpha.md")).unwrap(), source.as_bytes());

    let mut apply_args = args;
    apply_args.push(arg("--apply"));
    let applied = invoke(&apply_args);
    assert_eq!(
        applied.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(json(&applied)["status"], "partial");
    assert_eq!(fs::read(vault.join("Alpha.md")).unwrap(), source.as_bytes());
}

#[test]
fn remap_value_updates_an_app_stored_value_and_schema() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(vault.join("Alpha.md"), "A neutral entry.\n").unwrap();
    fs::write(
        vault.join(".notes-app/schemas/entry.schema.json"),
        br#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{"status":{"type":"string","enum":["active"],"x-notes":{"storage":"app"}}}}"#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/remap-status.json"),
        br#"{"id":"remap-status","steps":[{"remap_value":{"field":"status","map":{"active":"paused"}}}]}"#,
    )
    .unwrap();
    fs::create_dir_all(&app_data).unwrap();
    let catalog = Catalog::open(&vault, &app_data.join("seed-device.json")).unwrap();
    let note_id = catalog.ensure_note_identity("Alpha.md").unwrap();
    catalog
        .set_app_property(&note_id, "status", serde_json::json!("active"), &[])
        .unwrap();
    let args = vec![
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("remap-status"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ];
    let plan = invoke(&args);
    assert_eq!(
        plan.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    assert_eq!(json(&plan)["catalog_changes"][0]["value"], "paused");

    let mut apply_args = args;
    apply_args.push(arg("--apply"));
    let applied = invoke(&apply_args);
    assert_eq!(
        applied.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&applied.stdout),
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(json(&applied)["status"], "applied");
    let catalog = Catalog::open_read_only(&vault).unwrap();
    assert_eq!(
        catalog.app_property(&note_id, "status").value,
        Some(serde_json::json!("paused"))
    );
    let schema: serde_json::Value = serde_json::from_slice(
        &fs::read(vault.join(".notes-app/schemas/entry.schema.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(schema["properties"]["status"]["enum"][0], "paused");
}

/// One device changed a value while another cleared it. Neither answer may be lost, so every
/// kind of step leaves the value alone and says so.
#[test]
fn a_value_changed_on_one_device_and_cleared_on_another_is_reported_by_every_step() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::create_dir_all(&app_data).unwrap();
    fs::write(vault.join("Alpha.md"), "A neutral entry.\n").unwrap();
    fs::write(
        vault.join(".notes-app/schemas/entry.schema.json"),
        br#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{"status":{"type":"string","x-notes":{"storage":"app"}}}}"#,
    )
    .unwrap();
    let steps = [
        (
            "move",
            r#"{"change_storage":{"field":"status","from":"app","to":"markdown"}}"#,
        ),
        (
            "remap",
            r#"{"remap_value":{"field":"status","map":{"active":"paused"}}}"#,
        ),
        (
            "rename",
            r#"{"rename_field":{"from":"status","to":"state"}}"#,
        ),
    ];
    for (id, step) in steps {
        fs::write(
            vault.join(format!(".notes-app/migrations/{id}.json")),
            format!(r#"{{"id":"{id}","steps":[{step}]}}"#),
        )
        .unwrap();
    }
    let first = Catalog::open(&vault, &app_data.join("first.json")).unwrap();
    let note_id = first.ensure_note_identity("Alpha.md").unwrap();
    let active = serde_json::json!("active");
    let shared = first
        .set_app_property(&note_id, "status", active, &[])
        .unwrap();

    // The second device has the first one's history, then works on its own copy.
    let other_vault = temp.path().join("other-vault");
    copy_directory(&vault, &other_vault);
    let second = Catalog::open(&other_vault, &app_data.join("second.json")).unwrap();
    first
        .set_app_property(
            &note_id,
            "status",
            serde_json::json!("later"),
            &shared.heads,
        )
        .unwrap();
    second
        .set_app_property(&note_id, "other", serde_json::json!("value"), &[])
        .unwrap();
    second
        .retire_app_property(&note_id, "status", &shared.heads)
        .unwrap();
    copy_directory(
        &other_vault.join(".notes-app/catalog"),
        &vault.join(".notes-app/catalog"),
    );
    let state = Catalog::open_read_only(&vault)
        .unwrap()
        .app_property(&note_id, "status");
    assert!(state.conflicted && !state.present, "{state:?}");

    for (id, _) in steps {
        let plan = invoke(&[
            arg("migrate"),
            vault.as_os_str().to_owned(),
            arg(id),
            arg("--data-dir"),
            app_data.as_os_str().to_owned(),
        ]);
        let plan = json(&plan);
        assert_eq!(
            plan["skipped"],
            serde_json::json!([{"path": "Alpha.md", "reason": "catalog_conflict:status"}]),
            "{id}"
        );
        assert_eq!(plan["catalog_changes"], serde_json::json!([]), "{id}");
    }
}

#[test]
fn split_slot_plans_and_applies_delimited_text_as_typed_links() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let source = "---\nlinks: Alpha; Beta\n---\nA neutral entry.\n";
    let schema = br#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{"links":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}}}}"#;
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(vault.join("Alpha.md"), source).unwrap();
    fs::write(vault.join(".notes-app/schemas/entry.schema.json"), schema).unwrap();
    fs::write(
        vault.join(".notes-app/migrations/split-links.json"),
        br#"{"id":"split-links","steps":[{"split_slot":{"field":"links","delimiter":";","schema":"entry"}}]}"#,
    )
    .unwrap();
    let args = vec![
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("split-links"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ];

    let plan = invoke(&args);
    assert_eq!(
        plan.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let report = json(&plan);
    assert_eq!(report["status"], "planned");
    assert!(report["skipped"].as_array().unwrap().is_empty());
    assert_eq!(report["files"].as_array().unwrap().len(), 1);
    assert_eq!(report["files"][0]["path"], "Alpha.md");
    assert_eq!(
        report["files"][0]["patches"][0]["replacement"],
        r#"["[[Alpha]]","[[Beta]]"]"#
    );
    assert_eq!(fs::read(vault.join("Alpha.md")).unwrap(), source.as_bytes());
    assert_eq!(
        fs::read(vault.join(".notes-app/schemas/entry.schema.json")).unwrap(),
        schema
    );

    let mut apply_args = args;
    apply_args.push(arg("--apply"));
    let applied = invoke(&apply_args);
    assert_eq!(
        applied.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&applied.stdout),
        String::from_utf8_lossy(&applied.stderr)
    );
    let applied_report = json(&applied);
    assert_eq!(applied_report["status"], "applied");
    assert!(applied_report["skipped"].as_array().unwrap().is_empty());
    assert_eq!(
        fs::read(vault.join("Alpha.md")).unwrap(),
        b"---\nlinks: [\"[[Alpha]]\",\"[[Beta]]\"]\n---\nA neutral entry.\n"
    );
}

#[test]
fn split_slot_converts_app_stored_text_to_typed_links() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(vault.join("Alpha.md"), "A neutral entry.\n").unwrap();
    fs::write(
        vault.join(".notes-app/schemas/entry.schema.json"),
        br#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{"links":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}},"x-notes":{"storage":"app"}}}}"#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/split-links.json"),
        br#"{"id":"split-links","steps":[{"split_slot":{"field":"links","delimiter":";","schema":"entry"}}]}"#,
    )
    .unwrap();
    fs::create_dir_all(&app_data).unwrap();
    let catalog = Catalog::open(&vault, &app_data.join("seed-device.json")).unwrap();
    let note_id = catalog.ensure_note_identity("Alpha.md").unwrap();
    catalog
        .set_app_property(&note_id, "links", serde_json::json!("Alpha; Beta"), &[])
        .unwrap();
    let args = vec![
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("split-links"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ];

    let plan = invoke(&args);
    assert_eq!(
        plan.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let report = json(&plan);
    assert_eq!(report["status"], "planned");
    assert!(report["skipped"].as_array().unwrap().is_empty());
    assert_eq!(
        report["catalog_changes"][0]["value"],
        serde_json::json!(["[[Alpha]]", "[[Beta]]"])
    );
    assert_eq!(
        fs::read(vault.join("Alpha.md")).unwrap(),
        b"A neutral entry.\n"
    );

    let mut apply_args = args;
    apply_args.push(arg("--apply"));
    let applied = invoke(&apply_args);
    assert_eq!(
        applied.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&applied.stdout),
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(json(&applied)["status"], "applied");
    let catalog = Catalog::open_read_only(&vault).unwrap();
    assert_eq!(
        catalog.app_property(&note_id, "links").value,
        Some(serde_json::json!(["[[Alpha]]", "[[Beta]]"]))
    );
}

#[test]
fn schema_migration_preserves_bom_and_crlf() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let schema = concat!(
        "\u{feff}{\r\n",
        "  \"$id\": \"entry\",\r\n",
        "  \"x-notes\": {\"match\": [{\"folder\": \"**\"}]},\r\n",
        "  \"properties\": {\"status\": {\"type\": \"string\", \"x-notes\": {\"storage\": \"markdown\"}}}\r\n",
        "}\r\n"
    );
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(
        vault.join("Alpha.md"),
        "---\nstatus: active\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/schemas/entry.schema.json"),
        schema.as_bytes(),
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/move-status.json"),
        br#"{"id":"move-status","steps":[{"change_storage":{"field":"status","from":"markdown","to":"app"}}]}"#,
    )
    .unwrap();
    let mut args = vec![
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("move-status"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ];
    args.push(arg("--apply"));

    let applied = invoke(&args);
    assert_eq!(
        applied.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    let schema = fs::read(vault.join(".notes-app/schemas/entry.schema.json")).unwrap();
    assert!(schema.starts_with(b"\xEF\xBB\xBF"));
    assert!(schema.windows(2).any(|window| window == b"\r\n"));
    assert!(
        !schema
            .iter()
            .enumerate()
            .any(|(index, byte)| { *byte == b'\n' && (index == 0 || schema[index - 1] != b'\r') })
    );
}

#[test]
fn mixed_line_ending_schema_is_skipped_and_blocks_dependent_note_writes() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let source = b"---\nstatus: active\n---\nA neutral entry.\n";
    let schema = b"{\n  \"$id\": \"entry\",\r\n  \"x-notes\": {\"match\": [{\"folder\": \"**\"}]},\n  \"properties\": {\"status\": {\"type\": \"string\", \"x-notes\": {\"storage\": \"markdown\"}}}\r\n}\n";
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(vault.join("Alpha.md"), source).unwrap();
    fs::write(vault.join(".notes-app/schemas/entry.schema.json"), schema).unwrap();
    fs::write(
        vault.join(".notes-app/migrations/move-status.json"),
        br#"{"id":"move-status","steps":[{"change_storage":{"field":"status","from":"markdown","to":"app"}}]}"#,
    )
    .unwrap();
    let mut args = vec![
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("move-status"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ];
    let plan = invoke(&args);
    assert_eq!(
        plan.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let report = json(&plan);
    assert!(report["skipped"].as_array().unwrap().iter().any(|item| {
        item["path"] == ".notes-app/schemas/entry.schema.json"
            && item["reason"] == "mixed_line_endings"
    }));
    assert!(
        report["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|file| { file["path"] != "Alpha.md" })
    );
    assert!(report["skipped"].as_array().unwrap().iter().any(|item| {
        item["path"] == "Alpha.md" && item["reason"] == "migration_dependency_not_applied"
    }));

    args.push(arg("--apply"));
    let applied = invoke(&args);
    assert_eq!(
        applied.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&applied.stdout),
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(fs::read(vault.join("Alpha.md")).unwrap(), source);
    assert_eq!(
        fs::read(vault.join(".notes-app/schemas/entry.schema.json")).unwrap(),
        schema
    );
}

#[test]
fn migration_rejects_empty_fields_and_unknown_storage_placements() {
    for (id, step) in [
        ("empty-steps", ""),
        (
            "empty-field",
            r#"{"change_storage":{"field":" ","from":"markdown","to":"app"}}"#,
        ),
        (
            "bad-placement",
            r#"{"change_storage":{"field":"status","from":"app","to":"markdown","placement":"sidecar"}}"#,
        ),
    ] {
        let temp = TestDirectory::new();
        let vault = temp.path().join("vault");
        let app_data = temp.path().join("app-data");
        fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
        fs::write(
            vault.join(format!(".notes-app/migrations/{id}.json")),
            format!(r#"{{"id":"{id}","steps":[{step}]}}"#),
        )
        .unwrap();
        let output = invoke(&[
            arg("migrate"),
            vault.as_os_str().to_owned(),
            arg(id),
            arg("--data-dir"),
            app_data.as_os_str().to_owned(),
        ]);
        assert_eq!(
            output.status.code(),
            Some(1),
            "id={id} stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !app_data.exists(),
            "invalid plan created device-local state"
        );
    }
}

#[test]
fn note_migration_preserves_bom_crlf_and_unicode() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let source = concat!(
        "\u{feff}---\r\n",
        "café: déjà\r\n",
        "owner: Zoë 😀\r\n",
        "---\r\n",
        "A neutral entry with 日本語.\r\n"
    );
    let expected = concat!(
        "\u{feff}---\r\n",
        "café: déjà\r\n",
        "group: Zoë 😀\r\n",
        "---\r\n",
        "A neutral entry with 日本語.\r\n"
    );
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::write(vault.join("entry.md"), source.as_bytes()).unwrap();
    fs::write(
        vault.join(".notes-app/migrations/rename-owner.json"),
        br#"{"id":"rename-owner","steps":[{"rename_field":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();

    let applied = invoke(&[
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("rename-owner"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
        arg("--apply"),
    ]);
    assert_eq!(
        applied.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&applied.stdout),
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(json(&applied)["status"], "applied");
    assert_eq!(
        fs::read(vault.join("entry.md")).unwrap(),
        expected.as_bytes()
    );
}

#[test]
#[cfg(unix)]
fn unreadable_note_is_skipped_without_blocking_other_file_migrations() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let unreadable = vault.join("a-unreadable.md");
    let readable = vault.join("z-readable.md");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::write(&unreadable, "---\nowner: Alpha\n---\nA neutral entry.\n").unwrap();
    fs::write(&readable, "---\nowner: Alpha\n---\nA neutral entry.\n").unwrap();
    fs::write(
        vault.join(".notes-app/migrations/rename-owner.json"),
        br#"{"id":"rename-owner","steps":[{"rename_field":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();
    fs::create_dir_all(&app_data).unwrap();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o777)).unwrap();
    fs::set_permissions(&vault, fs::Permissions::from_mode(0o777)).unwrap();
    fs::set_permissions(vault.join(".notes-app"), fs::Permissions::from_mode(0o777)).unwrap();
    fs::set_permissions(
        vault.join(".notes-app/migrations"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    fs::set_permissions(&app_data, fs::Permissions::from_mode(0o777)).unwrap();
    fs::set_permissions(&readable, fs::Permissions::from_mode(0o666)).unwrap();
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();

    let mut command = Command::new(env!("CARGO_BIN_EXE_notes"));
    run_as_unprivileged(&mut command, &temp);
    let output = command
        .args([
            arg("migrate"),
            vault.as_os_str().to_owned(),
            arg("rename-owner"),
            arg("--data-dir"),
            app_data.as_os_str().to_owned(),
            arg("--apply"),
            arg("--json"),
        ])
        .output()
        .unwrap();
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o666)).unwrap();

    assert_eq!(
        output.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report = json(&output);
    assert!(report["skipped"].as_array().unwrap().iter().any(|item| {
        item["path"] == "a-unreadable.md"
            && item["reason"]
                .as_str()
                .unwrap_or_default()
                .starts_with("unavailable:")
    }));
    assert_eq!(
        fs::read(&unreadable).unwrap(),
        b"---\nowner: Alpha\n---\nA neutral entry.\n"
    );
    assert_eq!(
        fs::read(&readable).unwrap(),
        b"---\ngroup: Alpha\n---\nA neutral entry.\n"
    );
}

#[test]
fn stale_note_does_not_apply_its_catalog_migration_action() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    for index in 0..400 {
        fs::write(
            vault.join(format!("note-{index:04}.md")),
            "A neutral entry.\n",
        )
        .unwrap();
    }
    fs::write(
        vault.join("zzzz-stale.md"),
        "---\nowner: Alpha\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/schemas/entry.schema.json"),
        br#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{"owner":{"type":"string","x-notes":{"storage":"markdown"}}}}"#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/move-owner.json"),
        br#"{"id":"move-owner","steps":[{"change_storage":{"field":"owner","from":"markdown","to":"app"}}]}"#,
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args([
            arg("migrate"),
            vault.as_os_str().to_owned(),
            arg("move-owner"),
            arg("--data-dir"),
            app_data.as_os_str().to_owned(),
            arg("--apply"),
            arg("--json"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _journal = wait_for_migration_journal(&mut child, &app_data, "move-owner");
    let external_edit = "---\nowner: Alpha\n---\nExternal edit\n";
    fs::write(vault.join("zzzz-stale.md"), external_edit).unwrap();

    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report = json(&output);
    assert!(
        report["skipped"].as_array().unwrap().iter().any(|item| {
            item["path"] == "zzzz-stale.md" && item["reason"] == "revision_conflict"
        })
    );
    assert_eq!(
        fs::read(vault.join("zzzz-stale.md")).unwrap(),
        external_edit.as_bytes()
    );

    let catalog = Catalog::open_read_only(&vault).unwrap();
    if let Some(identity) = catalog.note_identity_for_path("zzzz-stale.md") {
        assert_eq!(
            catalog.app_property(&identity.id, "owner").value,
            None,
            "a stale note's catalog value was migrated"
        );
    }
}

#[test]
fn apply_reports_stale_missing_and_unavailable_files_without_replacing_them() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let external = temp.path().join("external.md");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    for index in 0..400 {
        fs::write(
            vault.join(format!("note-{index:04}.md")),
            "---\nowner: Alpha\n---\nA neutral entry.\n",
        )
        .unwrap();
    }
    fs::write(
        vault.join("z-stale.md"),
        "---\nowner: Alpha\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault.join("zz-missing.md"),
        "---\nowner: Alpha\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault.join("zzz-unavailable.md"),
        "---\nowner: Alpha\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(&external, "external file must remain unchanged\n").unwrap();
    fs::write(
        vault.join(".notes-app/migrations/rename-owner.json"),
        br#"{"id":"rename-owner","steps":[{"rename_field":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args([
            arg("migrate"),
            vault.as_os_str().to_owned(),
            arg("rename-owner"),
            arg("--data-dir"),
            app_data.as_os_str().to_owned(),
            arg("--apply"),
            arg("--json"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _journal = wait_for_migration_journal(&mut child, &app_data, "rename-owner");
    let external_edit = "---\nowner: Alpha\n---\nExternal edit\n";
    fs::write(vault.join("z-stale.md"), external_edit).unwrap();
    fs::remove_file(vault.join("zz-missing.md")).unwrap();
    #[cfg(unix)]
    {
        fs::remove_file(vault.join("zzz-unavailable.md")).unwrap();
        std::os::unix::fs::symlink(&external, vault.join("zzz-unavailable.md")).unwrap();
    }

    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report = json(&output);
    assert_eq!(report["status"], "partial");
    let skipped = report["skipped"].as_array().unwrap();
    assert!(
        skipped
            .iter()
            .any(|item| { item["path"] == "z-stale.md" && item["reason"] == "revision_conflict" })
    );
    assert!(skipped.iter().any(|item| {
        item["path"] == "zz-missing.md"
            && item["reason"]
                .as_str()
                .unwrap_or_default()
                .starts_with("unavailable:")
    }));
    #[cfg(unix)]
    assert!(skipped.iter().any(|item| {
        item["path"] == "zzz-unavailable.md"
            && item["reason"]
                .as_str()
                .unwrap_or_default()
                .starts_with("unavailable:")
    }));
    assert_eq!(
        fs::read(vault.join("z-stale.md")).unwrap(),
        external_edit.as_bytes()
    );
    assert!(!vault.join("zz-missing.md").exists());
    #[cfg(unix)]
    assert!(
        fs::symlink_metadata(vault.join("zzz-unavailable.md"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read(external).unwrap(),
        b"external file must remain unchanged\n"
    );
}

#[test]
fn oversized_migration_spec_is_rejected_without_writing_notes_or_local_state() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let note = b"---\nowner: Alpha\n---\nA neutral entry.\n";
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::write(vault.join("entry.md"), note).unwrap();
    let padding = "x".repeat(1024 * 1024);
    let spec = format!(
        r#"{{"id":"large-spec","description":"{padding}","steps":[{{"rename_field":{{"from":"owner","to":"group"}}}}]}}"#
    );
    assert!(spec.len() > 1024 * 1024);
    fs::write(vault.join(".notes-app/migrations/large-spec.json"), spec).unwrap();

    let output = invoke(&[
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("large-spec"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(vault.join("entry.md")).unwrap(), note);
    assert!(!app_data.exists());
}

#[test]
fn oversized_predicate_config_is_rejected_without_planning_a_partial_migration() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let note = b"---\nowner: Alpha\n---\nA neutral entry.\n";
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::write(vault.join("entry.md"), note).unwrap();
    fs::write(
        vault.join(".notes-app/predicates.json"),
        format!(
            r#"{{"owner":{{"cardinality":"one"}},"padding":"{}"}}"#,
            "x".repeat(16 * 1024 * 1024)
        ),
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/rename-owner.json"),
        br#"{"id":"rename-owner","steps":[{"rename_predicate":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();

    let output = invoke(&[
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("rename-owner"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(vault.join("entry.md")).unwrap(), note);
    assert!(!app_data.exists());
}

#[test]
fn malformed_declared_schema_is_rejected_before_any_migration_writes() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let note = b"---\nowner: Alpha\n---\nA neutral entry.\n";
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(vault.join("entry.md"), note).unwrap();
    fs::write(
        vault.join(".notes-app/schemas/entry.schema.json"),
        br#"{"$id":"entry","properties": "#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/migrations/rename-owner.json"),
        br#"{"id":"rename-owner","steps":[{"rename_field":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();

    let output = invoke(&[
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("rename-owner"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(vault.join("entry.md")).unwrap(), note);
    assert!(!app_data.exists());
}

#[test]
fn empty_vault_migration_is_a_deterministic_noop_and_can_be_recorded() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::write(
        vault.join(".notes-app/migrations/rename-owner.json"),
        br#"{"id":"rename-owner","steps":[{"rename_field":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();
    let args = [
        arg("migrate"),
        vault.as_os_str().to_owned(),
        arg("rename-owner"),
        arg("--data-dir"),
        app_data.as_os_str().to_owned(),
    ];

    let first = invoke(&args);
    let second = invoke(&args);
    assert_eq!(first.status.code(), Some(0));
    assert_eq!(second.status.code(), Some(0));
    assert_eq!(first.stdout, second.stdout);
    let plan = json(&first);
    assert_eq!(plan["status"], "planned");
    assert!(plan["files"].as_array().unwrap().is_empty());
    assert!(plan["skipped"].as_array().unwrap().is_empty());
    assert!(!app_data.exists());

    let apply = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(&args)
        .arg("--apply")
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(
        apply.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&apply.stdout),
        String::from_utf8_lossy(&apply.stderr)
    );
    assert_eq!(json(&apply)["status"], "applied");
    let catalog = Catalog::open_read_only(&vault).unwrap();
    assert_eq!(
        catalog
            .events()
            .iter()
            .filter(|event| event.kind == "migration.apply")
            .count(),
        1
    );
}
