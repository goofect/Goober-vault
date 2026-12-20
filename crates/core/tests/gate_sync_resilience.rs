//! Release gate 3 (roadmap section 10): sync and eviction resilience.
//!
//! Sync engines and cloud providers leave odd files in a vault: conflict copies, temporary
//! namespaces, 0-byte stubs and placeholders. Whatever subset of them appears, in the vault or in
//! the catalog folders, opening the vault must not abort, existing notes must keep their bytes,
//! and existing catalog history must never vanish or be rewritten.
//!
//! Real APFS dataless and Windows recall placeholders cannot be created on a Linux runner. They
//! are covered here by their observable shape (a 0-byte stub with no content) and, on Windows
//! runners, by the `storage::tests` and `d151_` jobs in `checks.yml`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use notes_core::VaultSession;
use proptest::prelude::*;

/// Names that arrive beside real notes. Each is (path relative to the vault, bytes).
const VAULT_INJECTIONS: &[(&str, &[u8])] = &[
    (
        "A.sync-conflict-20261207-101500-ABCDEF7.md",
        b"# A conflict\n",
    ),
    ("A (Alex's conflicted copy 2026-12-07).md", b"# A copy\n"),
    ("A (2).md", b"# A numbered\n"),
    (".syncthing.A.md.tmp", b"partial"),
    ("~syncthing~A.md.tmp", b"partial"),
    ("Stub.md", b""),
    ("Group/Stub too.md", b""),
    ("Placeholder.md.icloud", b"placeholder"),
    (".Placeholder.md.icloud", b"placeholder"),
    ("Truncated.md", b"---\ntags: [a"),
];

/// Names that arrive inside the catalog folders (relative to `.notes-app/catalog`).
const CATALOG_INJECTIONS: &[(&str, &[u8])] = &[
    ("ops-2.jsonl", b"{\"not\":\"a catalog line\"}\n"),
    (".syncthing.00000000000000000001.ndjson.tmp", b"{"),
    ("~syncthing~00000000000000000001.ndjson.tmp", b"{"),
    (
        "00000000000000000001.sync-conflict-20261207-101500-ABCDEF7.ndjson",
        b"{\"x\":1}\n",
    ),
    ("00000000000000000002.ndjson", b""),
    ("checkpoint-deadbeef.json", b"{ not json"),
    (
        "foreign-device/00000000000000000001.ndjson",
        b"{\"device_id\":\"foreign-device\",\"seq",
    ),
    ("foreign-device/00000000000000000002.ndjson", b""),
    (
        "foreign-device/.syncthing.00000000000000000003.ndjson.tmp",
        b"{",
    ),
];

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn catalog_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.join(".notes-app/catalog")];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn open_and_settle(vault: &Path, index: &Path) -> Vec<String> {
    let s =
        VaultSession::open(vault, index, |_| {}).expect("a sync artifact must never abort open");
    std::thread::sleep(Duration::from_millis(300));
    let paths = s.entries().iter().map(|e| e.path.clone()).collect();
    // Normal operation keeps working beside the artifacts.
    let _ = s.diagnostics();
    let _ = s.search("a", 10);
    s.reconcile();
    drop(s);
    paths
}

fn run_case(vault_picks: &[bool], catalog_picks: &[bool]) {
    let vault = tempfile::tempdir().unwrap();
    let index = tempfile::tempdir().unwrap();
    let root = vault.path();
    let note_a: &[u8] = b"# A\n\nSee [[B]]. ^a1\n";
    let note_b: &[u8] = b"# B\n";
    write(&root.join("A.md"), note_a);
    write(&root.join("B.md"), note_b);

    open_and_settle(root, index.path());
    let history: Vec<(PathBuf, Vec<u8>)> = catalog_files(root)
        .into_iter()
        .map(|p| {
            let bytes = fs::read(&p).unwrap();
            (p, bytes)
        })
        .collect();
    assert!(!history.is_empty(), "the first open writes catalog history");

    let device_dir = history[0]
        .0
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let device_name = history[0]
        .0
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_owned();
    for (pick, (name, bytes)) in vault_picks.iter().zip(VAULT_INJECTIONS) {
        if *pick {
            write(&root.join(name), bytes);
        }
    }
    for (pick, (name, bytes)) in catalog_picks.iter().zip(CATALOG_INJECTIONS) {
        if *pick {
            // Names without a folder land beside this device's own segments.
            let target = if name.contains('/') {
                device_dir.join(name)
            } else {
                device_dir.join(&device_name).join(name)
            };
            write(&target, bytes);
        }
    }

    // Open twice: a cold start over the artifacts, then a warm one over the existing index.
    for _ in 0..2 {
        let paths = open_and_settle(root, index.path());
        assert!(paths.iter().any(|p| p == "A.md"), "{paths:?}");
        assert!(paths.iter().any(|p| p == "B.md"), "{paths:?}");
    }

    assert_eq!(fs::read(root.join("A.md")).unwrap(), note_a);
    assert_eq!(fs::read(root.join("B.md")).unwrap(), note_b);
    for (path, original) in &history {
        let now = fs::read(path).unwrap_or_else(|e| panic!("{} vanished: {e}", path.display()));
        assert!(
            now.starts_with(original),
            "{} was rewritten, not appended to",
            path.display()
        );
    }
    for (pick, (name, bytes)) in vault_picks.iter().zip(VAULT_INJECTIONS) {
        if *pick {
            assert_eq!(
                &fs::read(root.join(name)).unwrap(),
                bytes,
                "{name} was altered"
            );
        }
    }
}

#[test]
fn every_artifact_at_once_never_aborts_open_or_loses_history() {
    run_case(&[true; 10], &[true; 9]);
}

#[test]
fn a_clean_vault_is_the_baseline() {
    run_case(&[false; 10], &[false; 9]);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn any_subset_of_artifacts_is_survivable(
        vault_picks in prop::collection::vec(any::<bool>(), 10),
        catalog_picks in prop::collection::vec(any::<bool>(), 9),
    ) {
        run_case(&vault_picks, &catalog_picks);
    }
}

/// Conflict copies are flagged, never merged and never deleted; a name match with no original
/// beside it flags nothing.
#[test]
fn conflict_copies_are_flagged_and_left_in_place() {
    let vault = tempfile::tempdir().unwrap();
    let index = tempfile::tempdir().unwrap();
    let root = vault.path();
    write(&root.join("A.md"), b"# A\n");
    write(
        &root.join("A.sync-conflict-20261207-101500-ABCDEF7.md"),
        b"# A other\n",
    );
    write(
        &root.join("Orphan.sync-conflict-20261207-101500-ABCDEF7.md"),
        b"# O\n",
    );
    let s = VaultSession::open(root, index.path(), |_| {}).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let flagged: Vec<String> = s
        .diagnostics()
        .into_iter()
        .filter(|d| format!("{:?}", d.kind) == "ConflictCopy")
        .map(|d| d.path)
        .collect();
    assert_eq!(flagged, ["A.sync-conflict-20261207-101500-ABCDEF7.md"]);
    drop(s);
    assert!(
        root.join("A.sync-conflict-20261207-101500-ABCDEF7.md")
            .exists()
    );
    assert!(
        root.join("Orphan.sync-conflict-20261207-101500-ABCDEF7.md")
            .exists()
    );
}
