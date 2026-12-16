//! Opening a vault may initialize declared app data, but never rewrites note content.
//! Once initialized, a read-only pass leaves both the vault and app data unchanged.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use notes_core::{VaultSession, census::census};

type Snapshot = BTreeMap<String, (Vec<u8>, Option<SystemTime>, bool)>;

/// Every file and folder under `root`, hidden ones included.
fn snapshot(root: &Path) -> Snapshot {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            let path = e.path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if meta.is_dir() {
                out.insert(
                    format!("{rel}/"),
                    (Vec::new(), None, meta.permissions().readonly()),
                );
                stack.push(path);
            } else {
                let bytes = fs::read(&path).unwrap_or_default();
                out.insert(
                    rel,
                    (bytes, meta.modified().ok(), meta.permissions().readonly()),
                );
            }
        }
    }
    out
}

fn write(root: &Path, path: &str, bytes: &[u8]) {
    let p = root.join(path);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

#[test]
fn opening_a_vault_only_initializes_app_data_and_never_rewrites_notes() {
    let vault = tempfile::tempdir().unwrap();
    let root = vault.path();
    write(root, "Home.md", b"---\ntags: [start]\naliases: [Index]\n---\n# Home\n\nSee [[Entry]], [[Entry#Section]], ![[pic.png]] and #tag. ^home\n");
    write(
        root,
        "Group/Entry.md",
        b"# Entry\n## Section\n- one ^g1\n\n| a |\n| - |\n\n^tbl\n\n> [!note] x\n> [[Home]]\n",
    );
    write(root, "Broken yaml.md", b"---\ntags: [a, b\n---\nbody\n");
    write(root, "Latin1.md", b"caf\xe9 \xff not utf-8\n");
    write(root, "CRLF.md", b"line one\r\nline two [[Home]]\r\n");
    write(root, "Group/pic.png", b"\x89PNG not really");
    write(root, ".obsidian/app.json", b"{}");
    write(root, ".trash/Old.md", b"old");
    write(root, "Empty.md", b"");
    fs::create_dir_all(root.join("Empty folder")).unwrap();
    let ro = root.join("Read only.md");
    fs::write(&ro, "# Read only [[Home]]").unwrap();
    let mut perms = fs::metadata(&ro).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&ro, perms).unwrap();

    // Give modification times room to differ if anything were rewritten.
    std::thread::sleep(Duration::from_millis(20));
    let before = snapshot(root);

    let index_dir = tempfile::tempdir().unwrap();
    {
        let s = VaultSession::open(root, index_dir.path(), |_| {}).unwrap();
        s.watch().unwrap();
        for e in s.entries() {
            let _ = s.render_note(&e.path);
            let _ = s.read_note_source(&e.path);
            let _ = s.backlinks(&e.path);
            let _ = s.anchors(&e.path);
            let _ = s.resolve_link(&e.name);
        }
        for q in ["entry", "home", "café", "\"", "*", "NEAR(", ""] {
            let _ = s.search(q, 50);
            let _ = s.suggest_links(q, 50);
        }
        let _ = s.tags().unwrap();
        let _ = s.notes_with_tag("start").unwrap();
        let _ = s.notes_with_property("tags", Some("start")).unwrap();
        let _ = s.property_keys().unwrap();
        let _ = s.property_values("tags", 10).unwrap();
        let _ = s.diagnostics();
        let _ = census(&s.vault());
        s.reconcile();
        s.rebuild_index();
        // Let the writer run its passes.
        std::thread::sleep(Duration::from_millis(1500));
        // Opening again reuses the index; nothing is written to the vault either way.
    }
    let again = VaultSession::open(root, index_dir.path(), |_| {}).unwrap();
    drop(again);

    let after = snapshot(root);
    let app_data = |snapshot: &Snapshot| {
        snapshot
            .iter()
            .filter(|(path, _)| path.as_str() == ".notes-app/" || path.starts_with(".notes-app/"))
            .map(|(path, value)| (path.clone(), value.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let initialized_app_data = app_data(&after);
    assert!(initialized_app_data.contains_key(".notes-app/vault.json"));
    assert!(initialized_app_data.contains_key(".notes-app/catalog/"));
    assert!(
        initialized_app_data
            .keys()
            .any(|path| path.starts_with(".notes-app/catalog/")
                && (path.ends_with(".json") || path.ends_with(".ndjson")))
    );

    // The first open may create the vault identity and catalog IDs, but every
    // pre-existing non-app path must retain its bytes, modification time, and mode.
    let before_content_paths = before
        .keys()
        .filter(|path| !path.starts_with(".notes-app/"))
        .cloned()
        .collect::<Vec<_>>();
    let after_content_paths = after
        .keys()
        .filter(|path| !path.starts_with(".notes-app/"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        before_content_paths, after_content_paths,
        "non-app paths appeared or disappeared"
    );
    for (path, value) in before
        .iter()
        .filter(|(path, _)| !path.starts_with(".notes-app/"))
    {
        assert_eq!(after.get(path), Some(value), "{path} changed");
    }

    let reopened = VaultSession::open(root, index_dir.path(), |_| {}).unwrap();
    drop(reopened);
    assert_eq!(
        app_data(&snapshot(root)),
        initialized_app_data,
        "a later read-only open does not change app data"
    );

    let mut perms = fs::metadata(&ro).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&ro, perms).unwrap();
}
