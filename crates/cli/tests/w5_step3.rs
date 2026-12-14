use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use notes_core::{Revision, index::Index, vault::Vault};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "notes-cli-w5-step3-{}-{unique}-{}",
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

fn args(values: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    values.into_iter().collect()
}

fn invoke_json(args: &[OsString]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(args)
        .arg("--json")
        .output()
        .unwrap()
}

fn json_value(output: &Output) -> serde_json::Value {
    let value = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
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

fn successful_json(args: &[OsString]) -> (Output, serde_json::Value) {
    let output = invoke_json(args);
    assert_eq!(
        output.status.code(),
        Some(0),
        "command failed: {}\n{}",
        args.iter()
            .map(|arg| arg.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    let value = json_value(&output);
    (output, value)
}

fn word(value: &str) -> OsString {
    value.into()
}

fn path_arg(path: &Path) -> OsString {
    path.as_os_str().to_owned()
}

#[test]
fn every_cli_subcommand_has_deterministic_json_output() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let settings = temp.path().join("settings");
    let index_path = temp.path().join("index/vault.sqlite");
    let note_path = vault_path.join("Alpha.md");
    let note = "---\nstatus: active\n---\nA neutral entry.\n";
    fs::create_dir_all(&vault_path).unwrap();
    fs::create_dir_all(&settings).unwrap();
    fs::write(&note_path, note).unwrap();

    let vault = Vault::open(&vault_path).unwrap();
    let (mut index, _) = Index::open(&index_path).unwrap();
    index.sync(&vault).unwrap();
    drop(index);

    let request_path = temp.path().join("request.json");
    fs::write(
        &request_path,
        br#"{"scope":"notes","filters":[],"formula_ids":[],"cursor":null,"page_size":10,"today":"2026-12-11"}"#,
    )
    .unwrap();

    let stable_commands = vec![
        args([word("validate"), path_arg(&vault_path)]),
        args([word("tree"), path_arg(&vault_path)]),
        args([
            word("search"),
            path_arg(&vault_path),
            word("Alpha"),
            word("--index"),
            path_arg(&index_path),
        ]),
        args([
            word("query"),
            path_arg(&vault_path),
            word("--index"),
            path_arg(&index_path),
            word("--request-file"),
            path_arg(&request_path),
        ]),
        args([word("render"), path_arg(&vault_path), word("Alpha.md")]),
        args([word("census"), path_arg(&vault_path)]),
        args([
            word("index"),
            word("status"),
            path_arg(&vault_path),
            word("--index"),
            path_arg(&index_path),
            word("--settings-dir"),
            path_arg(&settings),
        ]),
        args([word("catalog"), word("conflicts"), path_arg(&vault_path)]),
        args([word("catalog"), word("devices"), path_arg(&vault_path)]),
        args([
            word("doctor"),
            path_arg(&vault_path),
            word("--index"),
            path_arg(&index_path),
            word("--settings-dir"),
            path_arg(&settings),
        ]),
    ];
    for command in &stable_commands {
        let (first, _) = successful_json(command);
        let (second, _) = successful_json(command);
        assert_eq!(
            first.stdout, second.stdout,
            "JSON bytes changed for {command:?}"
        );
    }

    let (_, tree) = successful_json(&stable_commands[1]);
    assert!(
        tree.as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["path"] == "Alpha.md")
    );
    let (_, search) = successful_json(&stable_commands[2]);
    assert_eq!(search[0]["path"], "Alpha.md");
    let (_, query) = successful_json(&stable_commands[3]);
    assert_eq!(query["rows"][0]["note"], "Alpha.md");
    let (_, rendered) = successful_json(&stable_commands[4]);
    assert!(rendered["html"].as_str().unwrap().contains("neutral entry"));
    assert!(rendered.get("render_ms").is_none());
    let (_, census) = successful_json(&stable_commands[5]);
    assert_eq!(census["notes"], 1);
    let (_, status) = successful_json(&stable_commands[6]);
    assert_eq!(status["status"], "ready");
    let (_, conflicts) = successful_json(&stable_commands[7]);
    assert_eq!(conflicts["conflicts"], 0);
    let (_, doctor) = successful_json(&stable_commands[9]);
    assert!(doctor["ok"].as_bool().unwrap());

    let rebuild = args([
        word("index"),
        word("rebuild"),
        path_arg(&vault_path),
        word("--index"),
        path_arg(&index_path),
        word("--settings-dir"),
        path_arg(&settings),
    ]);
    let (_, rebuilt) = successful_json(&rebuild);
    assert_eq!(rebuilt["status"], "rebuilt");
    assert!(rebuilt["ok"].as_bool().unwrap());
    let (_, devices) = successful_json(&stable_commands[8]);
    assert_eq!(devices["devices"].as_array().unwrap().len(), 1);

    let missing_index = temp.path().join("missing/index.sqlite");
    let missing_status = args([
        word("index"),
        word("status"),
        path_arg(&vault_path),
        word("--index"),
        path_arg(&missing_index),
        word("--settings-dir"),
        path_arg(&settings),
    ]);
    let (_, missing) = successful_json(&missing_status);
    assert_eq!(missing["status"], "missing");
    assert!(!missing_index.parent().unwrap().exists());

    let revision = Revision::of(note.as_bytes(), None).hash;
    let patch = args([
        word("patch"),
        path_arg(&vault_path),
        word("Alpha.md"),
        word("--data-dir"),
        path_arg(&temp.path().join("app-data")),
        word("--scope"),
        word("file"),
        word("--key"),
        word("label"),
        word("--value"),
        word("item"),
        word("--rev"),
        word(&revision),
    ]);
    let (_, patched) = successful_json(&patch);
    assert!(patched["revision"].as_str().is_some());
    let conflict = invoke_json(&patch);
    assert_eq!(conflict.status.code(), Some(2));
    let conflict: serde_json::Value = serde_json::from_slice(&conflict.stdout).unwrap();
    assert_eq!(conflict["exit_code"], 2);

    let checkpoint = args([
        word("catalog"),
        word("checkpoint"),
        path_arg(&vault_path),
        word("--index"),
        path_arg(&index_path),
        word("--settings-dir"),
        path_arg(&settings),
    ]);
    let (_, checkpoint) = successful_json(&checkpoint);
    assert!(checkpoint["checkpoint"].as_str().is_some());

    for (source, destination, operation) in [
        (vault_path.clone(), temp.path().join("export"), "export"),
        (
            temp.path().join("export"),
            temp.path().join("import"),
            "import",
        ),
        (vault_path.clone(), temp.path().join("backup"), "backup"),
    ] {
        if operation == "import" {
            fs::create_dir(&destination).unwrap();
        }
        let command = args([
            word("transfer"),
            word(operation),
            path_arg(&source),
            path_arg(&destination),
        ]);
        let (_, report) = successful_json(&command);
        if operation == "backup" {
            assert!(report["manifest_blake3"].as_str().is_some());
            assert!(report["files"].is_array());
        } else {
            assert!(report["ok"].as_bool().unwrap());
            assert!(report["report"]["copied"].is_array());
        }
    }
}

#[test]
fn json_errors_keep_the_documented_exit_codes() {
    let temp = TestDirectory::new();
    let invalid = invoke_json(&args([
        word("validate"),
        path_arg(&temp.path().join("missing-vault")),
    ]));
    assert_eq!(invalid.status.code(), Some(1));
    let invalid_value = json_value(&invalid);
    assert_eq!(
        invalid.stdout,
        invoke_json(&args([
            word("validate"),
            path_arg(&temp.path().join("missing-vault")),
        ]))
        .stdout
    );
    assert_eq!(invalid_value["exit_code"], 1);

    let bad_arguments = invoke_json(&args([word("tree")]));
    assert_eq!(bad_arguments.status.code(), Some(1));
    let bad_arguments = json_value(&bad_arguments);
    assert_eq!(bad_arguments["exit_code"], 1);

    let vault = temp.path().join("vault");
    let settings = temp.path().join("settings");
    fs::create_dir(&vault).unwrap();
    fs::create_dir(&settings).unwrap();
    let doctor = invoke_json(&args([
        word("doctor"),
        path_arg(&vault),
        word("--index"),
        path_arg(&vault.join("inside.sqlite")),
        word("--settings-dir"),
        path_arg(&settings),
    ]));
    assert_eq!(doctor.status.code(), Some(1));
    let doctor = json_value(&doctor);
    assert!(!doctor["ok"].as_bool().unwrap());
    assert_eq!(doctor["storage"][0]["location"], "inside_vault");
    assert_eq!(doctor["exit_code"], 1);
}

#[test]
fn json_patch_preserves_bom_crlf_unicode_and_rejects_a_stale_revision() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let note_path = vault.join("entry-Δ.md");
    let data_dir = temp.path().join("app-data");
    let source = "\u{feff}---\r\nstatus: active\r\n---\r\nCafé 🧭\r\n";
    fs::create_dir_all(&vault).unwrap();
    fs::write(&note_path, source.as_bytes()).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;
    let patch = args([
        word("patch"),
        path_arg(&vault),
        word("entry-Δ.md"),
        word("--data-dir"),
        path_arg(&data_dir),
        word("--scope"),
        word("file"),
        word("--key"),
        word("status"),
        word("--value"),
        word("café 🌱"),
        word("--rev"),
        word(&revision),
    ]);

    let (_, saved) = successful_json(&patch);
    let patched = fs::read(&note_path).unwrap();
    assert!(patched.starts_with(b"\xef\xbb\xbf"));
    assert!(
        patched
            .windows("Café 🧭".len())
            .any(|part| part == "Café 🧭".as_bytes())
    );
    assert!(
        patched
            .windows("café 🌱".len())
            .any(|part| part == "café 🌱".as_bytes())
    );
    assert!(
        patched
            .iter()
            .enumerate()
            .all(|(index, byte)| { *byte != b'\n' || (index > 0 && patched[index - 1] == b'\r') })
    );
    assert_eq!(saved["revision"], Revision::of(&patched, None).hash);

    let conflict = invoke_json(&patch);
    assert_eq!(conflict.status.code(), Some(2));
    let conflict_value = json_value(&conflict);
    assert_eq!(conflict_value["exit_code"], 2);
    assert_eq!(fs::read(&note_path).unwrap(), patched);
}

#[test]
fn json_mode_returns_empty_results_and_stable_bytes_for_an_empty_vault() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let index_path = temp.path().join("index/vault.sqlite");
    let request_path = temp.path().join("request.json");
    fs::create_dir(&vault_path).unwrap();
    let vault = Vault::open(&vault_path).unwrap();
    let (mut index, _) = Index::open(&index_path).unwrap();
    index.sync(&vault).unwrap();
    drop(index);
    fs::write(
        &request_path,
        br#"{"scope":"notes","filters":[],"formula_ids":[],"cursor":null,"page_size":10,"today":"2026-12-11"}"#,
    )
    .unwrap();

    let commands = [
        args([word("validate"), path_arg(&vault_path)]),
        args([word("tree"), path_arg(&vault_path)]),
        args([
            word("search"),
            path_arg(&vault_path),
            word(""),
            word("--index"),
            path_arg(&index_path),
        ]),
        args([
            word("query"),
            path_arg(&vault_path),
            word("--index"),
            path_arg(&index_path),
            word("--request-file"),
            path_arg(&request_path),
        ]),
        args([word("census"), path_arg(&vault_path)]),
    ];
    let values = commands
        .iter()
        .map(|command| {
            let (first, value) = successful_json(command);
            let (second, _) = successful_json(command);
            assert_eq!(first.stdout, second.stdout);
            value
        })
        .collect::<Vec<_>>();
    assert_eq!(values[0]["diagnostics"], serde_json::json!([]));
    assert_eq!(values[1], serde_json::json!([]));
    assert_eq!(values[2], serde_json::json!([]));
    assert_eq!(values[3]["rows"], serde_json::json!([]));
    assert_eq!(values[4]["notes"], 0);
}

#[test]
fn json_errors_cover_invalid_declarations_missing_notes_and_query_limits() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let index_path = temp.path().join("index/vault.sqlite");
    let settings = temp.path().join("settings");
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::create_dir(&settings).unwrap();
    fs::write(vault.join(".notes-app/schemas/broken.schema.json"), "{").unwrap();
    let core_vault = Vault::open(&vault).unwrap();
    let (mut index, _) = Index::open(&index_path).unwrap();
    index.sync(&core_vault).unwrap();
    drop(index);

    let validation = invoke_json(&args([word("validate"), path_arg(&vault)]));
    assert_eq!(validation.status.code(), Some(0));
    let validation_value = json_value(&validation);
    assert!(
        validation_value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| { item["code"] == "invalid_schema" })
    );

    let strict = invoke_json(&args([
        word("validate"),
        path_arg(&vault),
        word("--strict"),
    ]));
    assert_eq!(strict.status.code(), Some(1));
    let strict_value = json_value(&strict);
    assert_eq!(strict_value["diagnostics"], validation_value["diagnostics"]);
    assert_eq!(strict_value["exit_code"], 1);

    let missing_note = invoke_json(&args([
        word("render"),
        path_arg(&vault),
        word("missing.md"),
    ]));
    assert_eq!(missing_note.status.code(), Some(1));
    assert_eq!(json_value(&missing_note)["exit_code"], 1);

    let request_path = temp.path().join("oversized-request.json");
    fs::write(
        &request_path,
        br#"{"scope":"notes","filters":[],"formula_ids":[],"cursor":null,"page_size":1001,"today":"2026-12-11"}"#,
    )
    .unwrap();
    let oversized = invoke_json(&args([
        word("query"),
        path_arg(&vault),
        word("--index"),
        path_arg(&index_path),
        word("--request-file"),
        path_arg(&request_path),
    ]));
    assert_eq!(oversized.status.code(), Some(1));
    assert_eq!(json_value(&oversized)["exit_code"], 1);
}

#[test]
fn json_output_is_not_enabled_by_a_positional_value_named_json() {
    let temp = TestDirectory::new();
    let output = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(["tree", "--", "--json"])
        .current_dir(temp.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        output.stdout.is_empty(),
        "unexpected JSON mode: {:?}",
        output.stdout
    );
    assert!(String::from_utf8_lossy(&output.stderr).starts_with("error:"));
}

#[test]
fn racing_json_patch_commands_produce_one_save_and_one_conflict() {
    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    let source = "---\nstatus: initial\n---\nA neutral entry.\n";
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("entry.md"), source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;
    let start = std::sync::Arc::new(std::sync::Barrier::new(3));
    let patch = |value: &'static str| {
        args([
            word("patch"),
            path_arg(&vault),
            word("entry.md"),
            word("--data-dir"),
            path_arg(&data_dir),
            word("--scope"),
            word("file"),
            word("--key"),
            word("status"),
            word("--value"),
            word(value),
            word("--rev"),
            word(&revision),
        ])
    };
    let run = |value, start: std::sync::Arc<std::sync::Barrier>| {
        let command = patch(value);
        std::thread::spawn(move || {
            start.wait();
            invoke_json(&command)
        })
    };
    let first = run("one", start.clone());
    let second = run("two", start.clone());
    start.wait();
    let outputs = [first.join().unwrap(), second.join().unwrap()];
    assert_eq!(
        outputs
            .iter()
            .filter(|output| output.status.code() == Some(0))
            .count(),
        1
    );
    assert_eq!(
        outputs
            .iter()
            .filter(|output| output.status.code() == Some(2))
            .count(),
        1
    );
    for output in &outputs {
        let value = json_value(output);
        match output.status.code() {
            Some(0) => assert!(value["revision"].as_str().is_some()),
            Some(2) => assert_eq!(value["exit_code"], 2),
            code => panic!("unexpected exit code: {code:?}"),
        }
    }
    let saved = fs::read_to_string(vault.join("entry.md")).unwrap();
    assert!(saved.contains("status: one") ^ saved.contains("status: two"));
}

#[cfg(unix)]
#[test]
fn json_patch_reports_unreadable_notes_as_input_errors() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TestDirectory::new();
    let vault = temp.path().join("vault");
    let note_path = vault.join("entry.md");
    let source = "---\nstatus: active\n---\nA neutral entry.\n";
    fs::create_dir_all(&vault).unwrap();
    fs::write(&note_path, source).unwrap();
    fs::set_permissions(&note_path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&note_path).is_ok() {
        fs::set_permissions(&note_path, fs::Permissions::from_mode(0o644)).unwrap();
        return;
    }
    let patch = args([
        word("patch"),
        path_arg(&vault),
        word("entry.md"),
        word("--data-dir"),
        path_arg(&temp.path().join("app-data")),
        word("--scope"),
        word("file"),
        word("--key"),
        word("status"),
        word("--value"),
        word("updated"),
        word("--rev"),
        word(&Revision::of(source.as_bytes(), None).hash),
    ]);
    let output = invoke_json(&patch);
    fs::set_permissions(&note_path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(json_value(&output)["exit_code"], 1);
    assert_eq!(fs::read(&note_path).unwrap(), source.as_bytes());
}
