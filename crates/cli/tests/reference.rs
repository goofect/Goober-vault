//! `notes ref`: add a folder work, search it, and get suggestions for a note.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn notes(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(args)
        .output()
        .expect("run notes")
}

fn json(output: &Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("JSON output")
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn adds_searches_and_suggests() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("reference");
    write(
        &source.join("alpha.md"),
        "# Alpha\n\nAlpha is the first topic in the group.\n",
    );
    write(
        &source.join("beta.md"),
        "# Beta\n\nBeta follows [Alpha](alpha.md) in the group.\n",
    );
    let data = temp.path().join("data");
    let vault = temp.path().join("vault");
    write(&vault.join("item.md"), "Notes about Alpha and its group.\n");
    let data_arg = data.to_str().unwrap();

    let added = json(&notes(&[
        "--json",
        "ref",
        "add",
        source.to_str().unwrap(),
        "--data-dir",
        data_arg,
    ]));
    assert_eq!(added["finished"], true);
    assert_eq!(added["work"]["status"], "ready");
    assert_eq!(added["work"]["article_count"], 2);

    let works = json(&notes(&["--json", "ref", "works", "--data-dir", data_arg]));
    assert_eq!(works.as_array().unwrap().len(), 1);

    let found = json(&notes(&[
        "--json",
        "ref",
        "search",
        "first topic",
        "--data-dir",
        data_arg,
    ]));
    assert_eq!(found["hits"][0]["title"], "Alpha");

    let suggested = json(&notes(&[
        "--json",
        "ref",
        "suggest",
        vault.to_str().unwrap(),
        "item.md",
        "--data-dir",
        data_arg,
    ]));
    assert_eq!(suggested["groups"][0]["title"], "Alpha");

    let escape = notes(&[
        "ref",
        "suggest",
        vault.to_str().unwrap(),
        "../reference/alpha.md",
        "--data-dir",
        data_arg,
    ]);
    assert!(!escape.status.success());
}

#[test]
fn refuses_a_data_folder_inside_a_vault_without_creating_anything() {
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    write(&vault.join("item.md"), "Alpha\n");
    let inside = vault.to_str().unwrap();
    let output = notes(&["ref", "suggest", inside, "item.md", "--data-dir", inside]);
    assert!(!output.status.success());
    assert!(!vault.join("library").exists());

    fs::create_dir_all(vault.join(".notes-app")).unwrap();
    let output = notes(&["ref", "works", "--data-dir", inside]);
    assert!(!output.status.success());
    assert!(!vault.join("library").exists());
}
