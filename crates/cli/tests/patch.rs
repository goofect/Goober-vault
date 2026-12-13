use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use notes_core::Revision;

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "notes-cli-patch-{}-{unique}-{}",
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

fn invoke_patch(
    vault: &Path,
    data_dir: &Path,
    revision: &str,
    value: &str,
    replace: Option<&str>,
) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_notes"));
    command
        .arg("patch")
        .arg(vault)
        .arg("Alpha.md")
        .arg("--data-dir")
        .arg(data_dir)
        .arg("--scope")
        .arg("file")
        .arg("--key")
        .arg("parent")
        .arg("--value")
        .arg(value)
        .arg("--rev")
        .arg(revision);
    if let Some(replace) = replace {
        command.arg("--replace").arg(replace);
    }
    command.output().unwrap()
}

#[test]
fn patch_requires_replace_confirmation_and_stale_revisions_exit_two() {
    let temp = TestDirectory::new();
    let vault_path = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(vault_path.join(".notes-app")).unwrap();
    fs::write(
        vault_path.join(".notes-app/predicates.json"),
        r#"{"parent":{"cardinality":"one"}}"#,
    )
    .unwrap();
    let source = "---\nparent: \"[[Beta]]\" # keep this comment\n---\nA neutral entry.\n";
    let note_path = vault_path.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let revision = Revision::of(source.as_bytes(), None).hash;

    let confirmation = invoke_patch(&vault_path, &data_dir, &revision, "[[Gamma]]", None);
    assert_eq!(confirmation.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&confirmation.stderr).contains("confirmation required"));
    assert_eq!(fs::read_to_string(&note_path).unwrap(), source);

    let stale_confirmation = invoke_patch(
        &vault_path,
        &data_dir,
        &revision,
        "[[Gamma]]",
        Some("[[Alpha]]"),
    );
    assert_eq!(
        stale_confirmation.status.code(),
        Some(2),
        "stale replace value must use conflict exit code 2"
    );
    assert_eq!(fs::read_to_string(&note_path).unwrap(), source);

    let saved = invoke_patch(
        &vault_path,
        &data_dir,
        &revision,
        "[[Gamma]]",
        Some("[[Beta]]"),
    );
    assert_eq!(
        saved.status.code(),
        Some(0),
        "patch failed: {}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let after_save = fs::read_to_string(&note_path).unwrap();
    assert!(after_save.contains("[[Gamma]]"));
    assert!(after_save.contains("# keep this comment"));

    let conflict = invoke_patch(
        &vault_path,
        &data_dir,
        &revision,
        "[[Delta]]",
        Some("[[Gamma]]"),
    );
    assert_eq!(
        conflict.status.code(),
        Some(2),
        "stale revision must use conflict exit code 2; stderr: {}",
        String::from_utf8_lossy(&conflict.stderr)
    );
    assert_eq!(fs::read_to_string(&note_path).unwrap(), after_save);
}
