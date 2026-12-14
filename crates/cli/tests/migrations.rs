use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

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

#[test]
fn split_slot_reports_its_undefined_link_conversion_without_mutating_data() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let app_data = temp.path().join("app-data");
    let source = "---\nlinks: Alpha; Beta\n---\nA neutral entry.\n";
    let schema = br#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{"links":{"type":"string"}}}"#;
    fs::create_dir_all(vault.join(".notes-app/migrations")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::write(vault.join("Alpha.md"), source).unwrap();
    fs::write(vault.join(".notes-app/schemas/entry.schema.json"), schema).unwrap();
    fs::write(
        vault.join(".notes-app/migrations/split-links.json"),
        br#"{"id":"split-links","steps":[{"split_slot":{"field":"links","delimiter":";"}}]}"#,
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
    assert_eq!(
        report["skipped"][0]["reason"],
        "split_slot_conversion_undefined"
    );
    assert!(report["files"].as_array().unwrap().is_empty());
    assert_eq!(fs::read(vault.join("Alpha.md")).unwrap(), source.as_bytes());
    assert_eq!(
        fs::read(vault.join(".notes-app/schemas/entry.schema.json")).unwrap(),
        schema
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
