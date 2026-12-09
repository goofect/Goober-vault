//! D58 relation-cache benchmark. Run explicitly in release mode:
//! `cargo test --release -p notes-core --test relation_cache_bench -- --ignored --nocapture`.

use std::fs;
use std::time::Instant;

use notes_core::{Vault, index::Index};
use tempfile::tempdir;

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn note_path(index: usize) -> String {
    format!("Alpha{index:05}.md")
}

fn write_chain(root: &std::path::Path, count: usize, reverse: bool) {
    for index in 0..count {
        let target = if reverse {
            index.checked_sub(1)
        } else if index + 1 < count {
            Some(index + 1)
        } else {
            None
        };
        let relation = target
            .map(|target| format!("---\nrelation: \"[[{}]]\"\n---\n", note_path(target)))
            .unwrap_or_default();
        fs::write(
            root.join(note_path(index)),
            format!("{relation}Entry {index}.\n"),
        )
        .unwrap();
    }
}

fn run_depth_case(depth: usize) {
    let directory = tempdir().unwrap();
    fs::create_dir_all(directory.path().join(".notes-app")).unwrap();
    fs::write(
        directory.path().join(".notes-app/predicates.json"),
        format!(r#"{{"relation":{{"transitive":true,"max_depth":{depth}}}}}"#),
    )
    .unwrap();
    let count = 256;
    write_chain(directory.path(), count, false);
    let vault = Vault::open(directory.path()).unwrap();
    let local = tempdir().unwrap();
    let (mut index, _) = Index::open(&local.path().join("index.sqlite")).unwrap();
    let (initial_ms, initial_transaction_ms) = {
        let start = Instant::now();
        let report = index.sync(&vault).unwrap();
        (elapsed_ms(start), report.ms)
    };
    let (full_ms, full_transaction_ms) = {
        let start = Instant::now();
        let report = index.rebuild(&vault).unwrap();
        (elapsed_ms(start), report.ms)
    };

    let path = note_path(0);
    let (edit_ms, edit_transaction_ms) = {
        fs::write(
            directory.path().join(&path),
            format!(
                "---\nrelation: \"[[{}]]\"\n---\nEntry edited.\n",
                note_path(count - 1)
            ),
        )
        .unwrap();
        let vault = Vault::open(directory.path()).unwrap();
        let start = Instant::now();
        let report = index.sync(&vault).unwrap();
        (elapsed_ms(start), report.ms)
    };
    eprintln!(
        "D58 depth={depth} notes={count}: initial_sync={initial_ms:.1}ms/{initial_transaction_ms:.1}ms_transaction full_rebuild={full_ms:.1}ms/{full_transaction_ms:.1}ms_transaction edit_sync={edit_ms:.1}ms/{edit_transaction_ms:.1}ms_transaction"
    );
}

#[test]
#[ignore = "D58 relation-cache benchmark; run explicitly in release mode"]
fn relation_cache_depth_and_bulk_benchmark() {
    for depth in [3, 12, 32] {
        run_depth_case(depth);
    }

    let directory = tempdir().unwrap();
    fs::create_dir_all(directory.path().join(".notes-app")).unwrap();
    fs::write(
        directory.path().join(".notes-app/predicates.json"),
        r#"{"relation":{"transitive":true,"max_depth":12}}"#,
    )
    .unwrap();
    let local = tempdir().unwrap();
    let (mut index, _) = Index::open(&local.path().join("index.sqlite")).unwrap();
    let count = 10_000;

    let (import_ms, import_transaction_ms) = {
        write_chain(directory.path(), count, false);
        let vault = Vault::open(directory.path()).unwrap();
        let start = Instant::now();
        let report = index.sync(&vault).unwrap();
        (elapsed_ms(start), report.ms)
    };
    let (migration_ms, migration_transaction_ms) = {
        write_chain(directory.path(), count, true);
        let vault = Vault::open(directory.path()).unwrap();
        let start = Instant::now();
        let report = index.sync(&vault).unwrap();
        (elapsed_ms(start), report.ms)
    };
    eprintln!(
        "D58 bulk edges={count}: import_sync={import_ms:.1}ms/{import_transaction_ms:.1}ms_transaction migration_sync={migration_ms:.1}ms/{migration_transaction_ms:.1}ms_transaction"
    );
}
