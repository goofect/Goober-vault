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
    let invalid: serde_json::Value = serde_json::from_slice(&invalid.stdout).unwrap();
    assert_eq!(invalid["exit_code"], 1);

    let bad_arguments = invoke_json(&args([word("tree")]));
    assert_eq!(bad_arguments.status.code(), Some(1));
    let bad_arguments: serde_json::Value = serde_json::from_slice(&bad_arguments.stdout).unwrap();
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
    let doctor: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
    assert!(!doctor["ok"].as_bool().unwrap());
    assert_eq!(doctor["storage"][0]["location"], "inside_vault");
    assert_eq!(doctor["exit_code"], 1);
}
