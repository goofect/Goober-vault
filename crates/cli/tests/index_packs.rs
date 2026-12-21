//! `notes index rebuild` reads device-local vocabulary packs like a session does (roadmap
//! section 5, ADR A001), so a CLI rebuild no longer drops pack concepts.

use std::fs;
use std::process::Command;

fn rebuild(vault: &std::path::Path, index: &std::path::Path, settings: &std::path::Path) {
    let output = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(["index", "rebuild"])
        .arg(vault)
        .arg("--index")
        .arg(index)
        .arg("--settings-dir")
        .arg(settings)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn pack_labels(index: &std::path::Path) -> i64 {
    let db = rusqlite::Connection::open(index).unwrap();
    db.query_row(
        "SELECT COUNT(*) FROM concept_labels WHERE origin='pack' AND label='Alpha term'",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

fn write_pack(data: &std::path::Path) {
    let pack = data.join("vocab/pk");
    fs::create_dir_all(pack.join("schemes")).unwrap();
    fs::create_dir_all(pack.join("concepts")).unwrap();
    fs::write(pack.join("schemes/alpha.json"), r#"{"title":"Alpha"}"#).unwrap();
    fs::write(
        pack.join("concepts/alpha.ndjson"),
        "{\"id\":\"c1\",\"labels\":[{\"label\":\"Alpha term\"}]}\n",
    )
    .unwrap();
}

#[test]
fn a_cli_rebuild_indexes_packs_from_the_data_folder_holding_the_index() {
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    let data = temp.path().join("data");
    let index = data.join("vaults/key/index.sqlite");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("Entry.md"), "Body\n").unwrap();
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    write_pack(&data);

    rebuild(&vault, &index, &data);
    assert_eq!(pack_labels(&index), 1);
}

#[test]
fn a_cli_rebuild_with_a_loose_index_path_reads_packs_beside_sync_json() {
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    let settings = temp.path().join("settings");
    let index = temp.path().join("loose/index.sqlite");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("Entry.md"), "Body\n").unwrap();
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    write_pack(&settings);

    rebuild(&vault, &index, &settings);
    assert_eq!(pack_labels(&index), 1);
}
