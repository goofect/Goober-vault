use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use notes_core::catalog::Catalog;
use notes_core::index::{Index, IndexReader};
use notes_core::vault::Vault;
use notes_core::views::SavedViewRequest;

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "notes-cli-query-{}-{unique}-{}",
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

fn invoke_query(vault: &Path, index: &Path, request: &Path, json: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_notes"));
    command
        .arg("query")
        .arg(vault)
        .arg("--index")
        .arg(index)
        .arg("--request-file")
        .arg(request);
    if json {
        command.arg("--json");
    }
    command.output().unwrap()
}

fn invoke_validate(vault: &Path, json: bool, strict: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_notes"));
    command.arg("validate").arg(vault);
    if json {
        command.arg("--json");
    }
    if strict {
        command.arg("--strict");
    }
    command.output().unwrap()
}

fn output_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn typed_query_cli_filters_orders_and_supports_parallel_read_only_formats() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let index_path = temp.path().join("index.sqlite");
    let request_path = temp.path().join("request.json");
    fs::create_dir_all(&vault_path).unwrap();

    // Create files out of display order to ensure the query output is deterministic.
    fs::write(
        vault_path.join("Zulu.md"),
        "---\nstatus: active\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault_path.join("Beta.md"),
        "---\nstatus: inactive\n---\nAnother neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault_path.join("Alpha.md"),
        "---\nstatus: active\n---\nA third neutral entry.\n",
    )
    .unwrap();

    let vault = Vault::open(&vault_path).unwrap();
    let (mut index, _) = Index::open(&index_path).unwrap();
    index.sync(&vault).unwrap();
    drop(index);

    let request = serde_json::json!({
        "scope": "notes",
        "filters": [{
            "property": "status",
            "operator": "equal",
            "value": "active"
        }],
        "formula_ids": [],
        "cursor": null,
        "page_size": 100,
        "today": "2026-12-11"
    });
    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
    let index_before = fs::read(&index_path).unwrap();

    let first = invoke_query(&vault_path, &index_path, &request_path, true);
    assert!(
        first.status.success(),
        "query failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    let page: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(
        page.as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>(),
        vec!["next_cursor", "rows"]
    );
    let rows = page["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["note"], "Alpha.md");
    assert_eq!(rows[1]["note"], "Zulu.md");
    assert!(rows.iter().all(|row| row["properties"].is_array()));
    assert_eq!(
        rows[0]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            "block_id",
            "entity_id",
            "formulas",
            "kind",
            "modified",
            "note",
            "properties"
        ]
    );
    assert_eq!(
        rows[0]["properties"][0]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            "axis",
            "conflicted",
            "diagnostics",
            "inheritance_depth",
            "key",
            "origin",
            "source",
            "source_block_id",
            "value",
            "value_type"
        ]
    );
    assert_eq!(rows[0]["properties"][0]["key"], "status");
    assert_eq!(rows[0]["properties"][0]["value"], "active");

    let parallel_a = {
        let vault = vault_path.clone();
        let index = index_path.clone();
        let request = request_path.clone();
        std::thread::spawn(move || invoke_query(&vault, &index, &request, true))
    };
    let parallel_b = {
        let vault = vault_path.clone();
        let index = index_path.clone();
        let request = request_path.clone();
        std::thread::spawn(move || invoke_query(&vault, &index, &request, true))
    };
    let parallel_a = parallel_a.join().unwrap();
    let parallel_b = parallel_b.join().unwrap();
    assert!(parallel_a.status.success());
    assert!(parallel_b.status.success());
    assert_eq!(parallel_a.stdout, parallel_b.stdout);
    assert_eq!(parallel_a.stdout, first.stdout);

    let human = invoke_query(&vault_path, &index_path, &request_path, false);
    assert!(
        human.status.success(),
        "human query failed: {}",
        String::from_utf8_lossy(&human.stderr)
    );
    let human = output_text(&human);
    assert!(human.contains("Alpha.md"));
    assert!(human.contains("Zulu.md"));
    assert!(!human.contains("Beta.md"));
    assert!(human.find("Alpha.md").unwrap() < human.find("Zulu.md").unwrap());

    assert_eq!(fs::read(&index_path).unwrap(), index_before);
}

#[test]
fn bad_arguments_exit_1_and_help_exits_0() {
    let run = |argument: &str| {
        Command::new(env!("CARGO_BIN_EXE_notes"))
            .arg(argument)
            .output()
            .unwrap()
    };
    // 2 is reserved for revision conflicts and partial migrations.
    assert_eq!(run("no-such-command").status.code(), Some(1));
    assert_eq!(run("--help").status.code(), Some(0));
    assert_eq!(run("--version").status.code(), Some(0));
}

#[test]
fn runtime_invalid_input_exits_1_not_conflict_code_2() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let index_path = temp.path().join("index.sqlite");
    let request_path = temp.path().join("request.json");
    fs::create_dir_all(&vault_path).unwrap();
    fs::write(vault_path.join("Alpha.md"), "A neutral entry.\n").unwrap();

    let vault = Vault::open(&vault_path).unwrap();
    let (mut index, _) = Index::open(&index_path).unwrap();
    index.sync(&vault).unwrap();
    drop(index);

    fs::write(&request_path, "not JSON").unwrap();
    let output = invoke_query(&vault_path, &index_path, &request_path, true);
    assert_eq!(
        output.status.code(),
        Some(1),
        "invalid query input must be exit 1; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn validate_reports_core_diagnostics_deterministically_and_never_writes() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let state_path = temp.path().join("device.json");
    fs::create_dir_all(vault_path.join(".notes-app/schemas")).unwrap();
    fs::write(
        vault_path.join(".notes-app/schemas/entry.schema.json"),
        r#"{
          "$id":"entry",
          "x-notes":{
            "match":[{"folder":"**"}],
            "shapes":[{"requires_if":{"when":"property(\"field_status\") == \"value_ready\"","require":["field_owner"]}}]
          },
          "required":["field_text"],
          "properties":{
            "field_text":{"type":"string"},
            "field_status":{"type":"string"},
            "relation_a":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}},
            "app_value":{"type":"string","x-notes":{"storage":"app"}}
          }
        }"#,
    )
    .unwrap();
    fs::write(
        vault_path.join(".notes-app/predicates.json"),
        r#"{"relation_a":{"cardinality":"one","acyclic":true}}"#,
    )
    .unwrap();
    fs::write(
        vault_path.join("Alpha.md"),
        "---\nfield_text: 12\nfield_status: value_ready\nrelation_a: [\"[[Bravo]]\", \"[[Charlie]]\"]\napp_value: local\n---\n",
    )
    .unwrap();
    fs::write(vault_path.join("Bravo.md"), "Bravo.\n").unwrap();
    fs::write(vault_path.join("Charlie.md"), "Charlie.\n").unwrap();
    fs::write(vault_path.join("Broken.md"), "---\nfield_text: [\n---\n").unwrap();

    let catalog = Catalog::open(&vault_path, &state_path).unwrap();
    let note_id = catalog.ensure_note_identity("Alpha.md").unwrap();
    catalog
        .set_app_property(&note_id, "app_value", serde_json::json!("stored"), &[])
        .unwrap();
    let event_count = catalog.events().len();
    drop(catalog);
    let alpha_before = fs::read(vault_path.join("Alpha.md")).unwrap();

    let first = invoke_validate(&vault_path, true, false);
    assert!(
        first.status.success(),
        "validate failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    let diagnostics = report["diagnostics"].as_array().unwrap();
    for code in [
        "invalid_frontmatter",
        "property_type",
        "shape_requires_if",
        "relation_cardinality",
        "storage_conflict",
    ] {
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic["code"] == code),
            "missing {code} in {report}"
        );
    }
    let mut sorted = diagnostics.clone();
    sorted.sort_by(|a, b| {
        (
            a["path"].as_str(),
            a["code"].as_str(),
            a["key"].as_str(),
            a["message"].as_str(),
        )
            .cmp(&(
                b["path"].as_str(),
                b["code"].as_str(),
                b["key"].as_str(),
                b["message"].as_str(),
            ))
    });
    assert_eq!(*diagnostics, sorted);
    let second = invoke_validate(&vault_path, true, false);
    assert!(second.status.success());
    assert_eq!(first.stdout, second.stdout);

    let strict = invoke_validate(&vault_path, true, true);
    assert_eq!(strict.status.code(), Some(1));
    let strict_report: serde_json::Value = serde_json::from_slice(&strict.stdout).unwrap();
    assert_eq!(strict_report["diagnostics"], report["diagnostics"]);
    assert_eq!(strict_report["exit_code"], 1);
    let catalog = Catalog::open_read_only(&vault_path).unwrap();
    assert_eq!(catalog.events().len(), event_count);
    assert_eq!(fs::read(vault_path.join("Alpha.md")).unwrap(), alpha_before);
}

fn invoke_view(vault: &Path, index: &Path, arguments: &[&str], json: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_notes"));
    command
        .arg("query")
        .arg(vault)
        .arg("--index")
        .arg(index)
        .args(arguments);
    if json {
        command.arg("--json");
    }
    command.output().unwrap()
}

/// A vault with three entries out of display order, one saved board view, and its index.
fn view_fixture(temp: &TestDirectory) -> (PathBuf, PathBuf) {
    let vault_path = temp.path().join("vault");
    let index_path = temp.path().join("index.sqlite");
    fs::create_dir_all(vault_path.join(".notes-app/views")).unwrap();
    fs::create_dir_all(vault_path.join("Group")).unwrap();
    fs::write(
        vault_path.join("Group/Zulu.md"),
        "---\nstatus: active\nrank: 1\n---\nA neutral entry.\n\n- [ ] item one\n",
    )
    .unwrap();
    fs::write(
        vault_path.join("Group/Beta.md"),
        "---\nstatus: inactive\nrank: 3\n---\nAnother neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault_path.join("Group/Alpha.md"),
        "---\nstatus: active\nrank: 2\n---\nA third neutral entry.\n",
    )
    .unwrap();
    fs::write(
        vault_path.join(".notes-app/views/entries.json"),
        r#"{
          "id":"entries","name":"Entries","kind":"board",
          "source":{"folder":"Group/**","where":"property(\"status\") == \"active\""},
          "fields":["status","rank"],"group_by":"status",
          "sort":[{"field":"rank","dir":"asc"}]
        }"#,
    )
    .unwrap();

    let vault = Vault::open(&vault_path).unwrap();
    let (mut index, _) = Index::open(&index_path).unwrap();
    index.sync(&vault).unwrap();
    drop(index);
    (vault_path, index_path)
}

#[test]
fn saved_view_query_matches_the_core_call_the_app_uses_and_never_writes() {
    let temp = TestDirectory::new();
    let (vault_path, index_path) = view_fixture(&temp);
    let index_before = fs::read(&index_path).unwrap();

    let output = invoke_view(
        &vault_path,
        &index_path,
        &["entries", "--today", "2026-12-11"],
        true,
    );
    assert!(
        output.status.success(),
        "view query failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();

    // The desktop app runs a saved view through this same reader call.
    let vault = Vault::open(&vault_path).unwrap();
    let reader = IndexReader::open(&index_path).unwrap();
    let expected = reader
        .run_saved_view(
            &vault,
            &SavedViewRequest {
                id: "entries".into(),
                focused_note: None,
                cursor: None,
                page_size: 100,
                today: "2026-12-11".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();
    drop(reader);
    assert_eq!(printed, serde_json::to_value(&expected).unwrap());

    let rows = printed["page"]["rows"].as_array().unwrap();
    let notes = rows
        .iter()
        .map(|row| row["note"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(notes, ["Group/Zulu.md", "Group/Alpha.md"]);
    assert_eq!(printed["groups"][0]["value"], "active");

    let again = invoke_view(
        &vault_path,
        &index_path,
        &["entries", "--today", "2026-12-11"],
        true,
    );
    assert_eq!(again.stdout, output.stdout);

    let human = invoke_view(
        &vault_path,
        &index_path,
        &["entries", "--today", "2026-12-11"],
        false,
    );
    assert!(human.status.success());
    let human = output_text(&human);
    assert!(human.starts_with("NOTE\tPROPERTIES\tFORMULAS\n"));
    assert!(human.find("Group/Zulu.md").unwrap() < human.find("Group/Alpha.md").unwrap());
    assert!(!human.contains("Group/Beta.md"));
    assert!(human.contains("group\t\"active\"\t2\n"));

    assert_eq!(fs::read(&index_path).unwrap(), index_before);
}

#[test]
fn expression_query_runs_a_typed_where_over_notes_or_blocks() {
    let temp = TestDirectory::new();
    let (vault_path, index_path) = view_fixture(&temp);
    let index_before = fs::read(&index_path).unwrap();

    let notes = invoke_view(
        &vault_path,
        &index_path,
        &["--expr", r#"property("status") == "inactive""#],
        true,
    );
    assert!(
        notes.status.success(),
        "expression query failed: {}",
        String::from_utf8_lossy(&notes.stderr)
    );
    let notes: serde_json::Value = serde_json::from_slice(&notes.stdout).unwrap();
    let rows = notes["page"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["note"], "Group/Beta.md");
    assert!(rows[0]["block_id"].is_null());

    let blocks = invoke_view(
        &vault_path,
        &index_path,
        &[
            "--expr",
            r#"property("status") == "active""#,
            "--scope",
            "blocks",
        ],
        true,
    );
    assert!(
        blocks.status.success(),
        "block expression query failed: {}",
        String::from_utf8_lossy(&blocks.stderr)
    );
    let blocks: serde_json::Value = serde_json::from_slice(&blocks.stdout).unwrap();
    let rows = blocks["page"]["rows"].as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|row| row["note"] != "Group/Beta.md"));

    // An expression is compiled by the core: bad syntax is invalid input, not a conflict.
    let invalid = invoke_view(&vault_path, &index_path, &["--expr", "property("], true);
    assert_eq!(invalid.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&invalid.stdout).unwrap();
    assert_eq!(error["exit_code"], 1);

    assert_eq!(fs::read(&index_path).unwrap(), index_before);
}

#[test]
fn view_query_rejects_missing_views_and_mixed_sources_with_exit_1() {
    let temp = TestDirectory::new();
    let (vault_path, index_path) = view_fixture(&temp);

    let missing = invoke_view(&vault_path, &index_path, &["no-such-view"], false);
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no-such-view"));

    for arguments in [
        &[][..],
        &["entries", "--expr", "true"][..],
        &["entries", "--request-file", "request.json"][..],
        &["--request-file", "request.json", "--page-size", "5"][..],
        &["entries", "--scope", "blocks"][..],
        &["entries", "--today", "11/12/2026"][..],
        &["entries", "--page-size", "0"][..],
    ] {
        let output = invoke_view(&vault_path, &index_path, arguments, false);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{arguments:?} must be invalid input; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
