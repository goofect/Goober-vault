use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use notes_core::{index::Index, vault::Vault};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "notes-cli-context-{}-{unique}-{}",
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

struct ContextFixture {
    vault: PathBuf,
    index: PathBuf,
    context: PathBuf,
}

fn fixture(temp: &TestDirectory, beta_heading_len: usize) -> ContextFixture {
    let vault = temp.path().join("vault");
    let index_path = temp.path().join("index/vault.sqlite");
    fs::create_dir_all(vault.join(".notes-app/schemas")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/contexts")).unwrap();
    fs::write(
        vault.join(".notes-app/schemas/item.schema.json"),
        br#"{
          "$id":"item",
          "x-notes":{"match":[{"property":"status","equals":"active"}]},
          "properties":{
            "status":{"type":"string"},
            "status_copy":{"type":"string","x-notes":{"formula":"property(\"status\")"}},
            "related":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}}
          }
        }"#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/predicates.json"),
        br#"{"related":{"transitive":true,"max_depth":2}}"#,
    )
    .unwrap();
    fs::write(
        vault.join("Alpha.md"),
        "---\nstatus: active\nrelated: [\"[[Beta]]\", \"[[Delta]]\"]\n---\n# Alpha heading\n\n- [ ] Alpha task\n",
    )
    .unwrap();
    fs::write(
        vault.join("Beta.md"),
        format!(
            "---\nstatus: active\nrelated: [\"[[Gamma]]\"]\n---\n# {}\n",
            "b".repeat(beta_heading_len)
        ),
    )
    .unwrap();
    fs::write(
        vault.join("Delta.md"),
        "---\nstatus: active\nrelated: [\"[[Gamma]]\"]\n---\n# Delta heading\n",
    )
    .unwrap();
    fs::write(
        vault.join("Gamma.md"),
        "---\nstatus: active\n---\n# Gamma heading\n",
    )
    .unwrap();

    let context_path = vault.join(".notes-app/contexts/neighborhood.json");
    fs::write(
        &context_path,
        br#"{
          "id":"neighborhood",
          "name":"Neighborhood",
          "hops":[
            {"predicate":"related","dir":"outgoing","depth":1},
            {"predicate":"related","dir":"outgoing","depth":1}
          ],
          "include":{"fields":["status","status_copy",{"file":"name"},{"file":"path"},{"file":"modified"}],"blocks":["heading","task"]},
          "max_chars":10000,
          "format":"json"
        }"#,
    )
    .unwrap();

    let vault_handle = Vault::open(&vault).unwrap();
    let (mut index, _) = Index::open(&index_path).unwrap();
    index.sync(&vault_handle).unwrap();
    drop(index);

    ContextFixture {
        vault,
        index: index_path,
        context: context_path,
    }
}

fn invoke(fixture: &ContextFixture, context_id: &str, note_path: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("context")
        .arg(&fixture.vault)
        .arg(context_id)
        .arg(note_path)
        .arg("--index")
        .arg(&fixture.index)
        .output()
        .unwrap()
}

fn invoke_json(fixture: &ContextFixture, context_id: &str, note_path: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("context")
        .arg(&fixture.vault)
        .arg(context_id)
        .arg(note_path)
        .arg("--index")
        .arg(&fixture.index)
        .arg("--json")
        .output()
        .unwrap()
}

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "stdout was not one JSON value: {error}: {:?}",
            output.stdout
        )
    })
}

#[test]
fn context_is_stable_read_only_and_follows_ordered_predicate_hops() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let alpha = fs::read(fixture.vault.join("Alpha.md")).unwrap();
    let beta = fs::read(fixture.vault.join("Beta.md")).unwrap();
    let delta = fs::read(fixture.vault.join("Delta.md")).unwrap();
    let gamma = fs::read(fixture.vault.join("Gamma.md")).unwrap();
    let context = fs::read(&fixture.context).unwrap();
    let predicates = fs::read(fixture.vault.join(".notes-app/predicates.json")).unwrap();
    let index = fs::read(&fixture.index).unwrap();

    let mut incoming_spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    incoming_spec["id"] = serde_json::json!("incoming");
    incoming_spec["name"] = serde_json::json!("Incoming");
    incoming_spec["hops"] = serde_json::json!([
        {"predicate":"related","dir":"incoming","depth":1}
    ]);
    let incoming_path = fixture.vault.join(".notes-app/contexts/incoming.json");
    fs::write(&incoming_path, serde_json::to_vec(&incoming_spec).unwrap()).unwrap();
    let incoming_before = fs::read(&incoming_path).unwrap();

    let first = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(
        first.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let second = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(second.status.code(), Some(0));
    assert_eq!(first.stdout, second.stdout);
    let wrapped_first = invoke_json(&fixture, "neighborhood", "Alpha.md");
    let wrapped_second = invoke_json(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(wrapped_first.status.code(), Some(0));
    assert_eq!(wrapped_first.stdout, wrapped_second.stdout);
    assert_eq!(
        json(&wrapped_first)["text"],
        String::from_utf8(first.stdout.clone()).unwrap()
    );

    let packet = json(&first);
    let notes = packet["notes"].as_array().unwrap();
    assert_eq!(
        notes
            .iter()
            .map(|note| note["path"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Alpha.md", "Beta.md", "Delta.md", "Gamma.md"]
    );
    assert_eq!(notes[0]["fields"][0]["field"], "status");
    assert_eq!(notes[0]["fields"][0]["value"], "active");
    assert_eq!(notes[0]["fields"][1]["value"]["value"]["value"], "active");
    assert_eq!(notes[0]["fields"][2]["value"], "Alpha");
    assert_eq!(notes[0]["fields"][3]["value"], "Alpha.md");
    assert_eq!(notes[0]["blocks"][0]["kind"], "heading");
    assert_eq!(notes[0]["blocks"][1]["kind"], "task");
    assert!(packet.get("omitted").is_none());

    let incoming = invoke(&fixture, "incoming", "Gamma.md");
    assert_eq!(incoming.status.code(), Some(0));
    let incoming_packet = json(&incoming);
    let incoming_paths = incoming_packet["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(incoming_paths, ["Gamma.md", "Beta.md", "Delta.md"]);

    assert_eq!(fs::read(fixture.vault.join("Alpha.md")).unwrap(), alpha);
    assert_eq!(fs::read(fixture.vault.join("Beta.md")).unwrap(), beta);
    assert_eq!(fs::read(fixture.vault.join("Delta.md")).unwrap(), delta);
    assert_eq!(fs::read(fixture.vault.join("Gamma.md")).unwrap(), gamma);
    assert_eq!(fs::read(&fixture.context).unwrap(), context);
    assert_eq!(
        fs::read(fixture.vault.join(".notes-app/predicates.json")).unwrap(),
        predicates
    );
    assert_eq!(fs::read(&incoming_path).unwrap(), incoming_before);
    assert_eq!(fs::read(&fixture.index).unwrap(), index);
}

#[test]
fn context_max_chars_stops_before_a_whole_note_and_counts_omissions() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 1200);
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["max_chars"] = serde_json::json!(700);
    fs::write(&fixture.context, serde_json::to_vec(&spec).unwrap()).unwrap();

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let packet = json(&output);
    let rendered = String::from_utf8(output.stdout).unwrap();
    assert!(rendered.chars().count() <= 700);
    assert_eq!(packet["notes"].as_array().unwrap().len(), 1);
    assert_eq!(packet["notes"][0]["path"], "Alpha.md");
    assert_eq!(packet["omitted"]["notes"], 3);
    assert_eq!(packet["omitted"]["blocks"], 3);
    assert!(!rendered.contains(&"b".repeat(1200)));
}

#[test]
fn context_rejects_an_unknown_id_and_a_hop_beyond_predicate_depth() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);

    let missing = invoke(&fixture, "missing", "Alpha.md");
    assert_eq!(missing.status.code(), Some(1));
    let unsafe_id = invoke(&fixture, "../neighborhood", "Alpha.md");
    assert_eq!(unsafe_id.status.code(), Some(1));

    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["hops"][0]["depth"] = serde_json::json!(3);
    fs::write(&fixture.context, serde_json::to_vec(&spec).unwrap()).unwrap();
    let invalid = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(invalid.status.code(), Some(1));

    spec["hops"][0]["depth"] = serde_json::json!(1);
    spec["include"]["blocks"] = serde_json::json!(["unknown"]);
    fs::write(&fixture.context, serde_json::to_vec(&spec).unwrap()).unwrap();
    let invalid_block = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(invalid_block.status.code(), Some(1));

    fs::write(&fixture.context, vec![b' '; 1024 * 1024 + 1]).unwrap();
    let oversized = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(oversized.status.code(), Some(1));
}

#[test]
fn context_markdown_format_is_bounded_and_includes_declared_text() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["format"] = serde_json::json!("markdown");
    spec["max_chars"] = serde_json::json!(2000);
    fs::write(&fixture.context, serde_json::to_vec(&spec).unwrap()).unwrap();

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let packet = String::from_utf8(output.stdout).unwrap();
    assert!(packet.starts_with("# Neighborhood\n\n## Alpha.md\n"));
    assert!(packet.contains("# Alpha heading"));
    assert!(packet.contains("Alpha task"));
    assert!(packet.chars().count() <= 2000);
}

#[cfg(unix)]
#[test]
fn context_refuses_symlinked_declarations() {
    use std::os::unix::fs::symlink;

    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let outside = temp.path().join("context.json");
    fs::copy(&fixture.context, &outside).unwrap();
    fs::remove_file(&fixture.context).unwrap();
    symlink(&outside, &fixture.context).unwrap();

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(output.status.code(), Some(1));
    assert!(outside.is_file());
}

#[test]
fn context_refuses_a_note_that_grew_after_indexing_without_writing_it() {
    use std::io::Write;

    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let note_path = fixture.vault.join("Alpha.md");
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(&note_path)
        .unwrap();
    file.write_all(b"An external edit after indexing.\n")
        .unwrap();
    drop(file);
    let edited = fs::read(&note_path).unwrap();

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(fs::read(note_path).unwrap(), edited);
}
