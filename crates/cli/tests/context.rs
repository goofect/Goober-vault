use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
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

fn save_spec(fixture: &ContextFixture, spec: &serde_json::Value) {
    fs::write(&fixture.context, serde_json::to_vec(spec).unwrap()).unwrap();
}

fn rebuild_index(fixture: &ContextFixture) {
    let vault = Vault::open(&fixture.vault).unwrap();
    let (mut index, _) = Index::open(&fixture.index).unwrap();
    index.sync(&vault).unwrap();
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
    assert!(packet.get("left_out").is_none());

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
fn context_max_chars_cuts_between_blocks_and_reports_left_out_counts() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    fs::write(
        fixture.vault.join("Alpha.md"),
        "# Alpha heading\n\n```text\nline one\nline two\n```\n",
    )
    .unwrap();
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["hops"] = serde_json::json!([]);
    spec["include"]["fields"] = serde_json::json!([]);
    spec["include"]["blocks"] = serde_json::json!(["heading", "code"]);
    spec["max_chars"] = serde_json::json!(10000);
    save_spec(&fixture, &spec);
    rebuild_index(&fixture);

    let full = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(full.status.code(), Some(0));
    let first_block = json(&full)["notes"][0]["blocks"][0].clone();
    let expected = serde_json::json!({
        "context_id":"neighborhood",
        "name":"Neighborhood",
        "notes":[{"path":"Alpha.md","fields":[],"blocks":[first_block.clone()]}],
        "left_out":{"notes":0,"blocks":1}
    });
    let max_chars = format!("{}\n", serde_json::to_string(&expected).unwrap())
        .chars()
        .count();
    spec["max_chars"] = serde_json::json!(max_chars);
    save_spec(&fixture, &spec);

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let packet = json(&output);
    let rendered = String::from_utf8(output.stdout).unwrap();
    assert!(rendered.chars().count() <= max_chars);
    assert_eq!(packet["notes"].as_array().unwrap().len(), 1);
    assert_eq!(packet["notes"][0]["path"], "Alpha.md");
    assert_eq!(
        packet["notes"][0]["blocks"],
        serde_json::json!([first_block])
    );
    assert_eq!(
        packet["left_out"],
        serde_json::json!({"notes":0,"blocks":1})
    );
    assert!(!rendered.contains("line one"));
    assert!(!rendered.contains("line two"));
}

#[test]
fn context_includes_tasks_and_counts_no_blocks_for_unheaded_notes() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    fs::write(
        fixture.vault.join("Alpha.md"),
        "---\nstatus: active\nrelated: [\"[[Beta]]\", \"[[Delta]]\"]\n---\n# Alpha heading\n",
    )
    .unwrap();
    fs::write(
        fixture.vault.join("Delta.md"),
        "---\nstatus: active\nrelated: [\"[[Gamma]]\"]\n---\n# Delta heading\n\n- [ ] Delta task\n",
    )
    .unwrap();
    rebuild_index(&fixture);

    let (index, _) = Index::open(&fixture.index).unwrap();
    let blocks = index.reader().unwrap().blocks("Delta.md").unwrap();
    assert!(blocks.blocks.iter().any(|block| block.kind == "task"));

    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["hops"] = serde_json::json!([
        {"predicate":"related","dir":"outgoing","depth":1}
    ]);
    spec["include"]["fields"] = serde_json::json!([]);
    spec["include"]["blocks"] = serde_json::json!(["task"]);
    spec["max_chars"] = serde_json::json!(10000);
    save_spec(&fixture, &spec);

    let full = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(
        full.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&full.stderr)
    );
    let full_packet = json(&full);
    let delta = full_packet["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["path"] == "Delta.md")
        .unwrap();
    assert_eq!(delta["blocks"][0]["kind"], "task");

    let expected = serde_json::json!({
        "context_id":"neighborhood",
        "name":"Neighborhood",
        "notes":[{"path":"Alpha.md","fields":[],"blocks":[]}],
        "left_out":{"notes":2,"blocks":0}
    });
    let max_chars = format!("{}\n", serde_json::to_string(&expected).unwrap())
        .chars()
        .count();
    spec["max_chars"] = serde_json::json!(max_chars);
    save_spec(&fixture, &spec);

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let packet = json(&output);
    let paths = packet["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["Alpha.md"]);
    assert_eq!(
        packet["left_out"],
        serde_json::json!({"notes":2,"blocks":0})
    );
}

#[test]
fn context_later_note_cut_counts_only_its_missing_blocks() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    fs::write(
        fixture.vault.join("Beta.md"),
        "---\nstatus: active\nrelated: [\"[[Gamma]]\"]\n---\n# Beta heading\n\n- [ ] Beta task\n",
    )
    .unwrap();
    fs::write(
        fixture.vault.join("Delta.md"),
        "---\nstatus: active\nrelated: [\"[[Gamma]]\"]\n---\n# Delta heading\n\n- [ ] Delta task\n",
    )
    .unwrap();
    rebuild_index(&fixture);

    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["include"]["fields"] = serde_json::json!([]);
    spec["include"]["blocks"] = serde_json::json!(["heading", "task"]);
    spec["max_chars"] = serde_json::json!(10000);
    save_spec(&fixture, &spec);

    let full = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(full.status.code(), Some(0));
    let full_packet = json(&full);
    assert_eq!(
        full_packet["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|note| note["path"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Alpha.md", "Beta.md", "Delta.md", "Gamma.md"]
    );
    let expected = serde_json::json!({
        "context_id":"neighborhood",
        "name":"Neighborhood",
        "notes":[
          {"path":"Alpha.md","fields":[],"blocks":full_packet["notes"][0]["blocks"]},
          {"path":"Beta.md","fields":[],"blocks":[full_packet["notes"][1]["blocks"][0]]}
        ],
        "left_out":{"notes":2,"blocks":1}
    });
    let max_chars = format!("{}\n", serde_json::to_string(&expected).unwrap())
        .chars()
        .count();
    spec["max_chars"] = serde_json::json!(max_chars);
    save_spec(&fixture, &spec);

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let packet = json(&output);
    assert_eq!(
        packet["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|note| note["path"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Alpha.md", "Beta.md"]
    );
    assert_eq!(packet["notes"][1]["blocks"].as_array().unwrap().len(), 1);
    assert_eq!(
        packet["left_out"],
        serde_json::json!({"notes":2,"blocks":1})
    );
}

#[test]
fn context_markdown_cut_ends_with_the_documented_marker() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    fs::write(
        fixture.vault.join("Alpha.md"),
        "# Alpha heading\n\n```text\nline one\nline two\n```\n",
    )
    .unwrap();
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["hops"] = serde_json::json!([]);
    spec["include"]["fields"] = serde_json::json!([]);
    spec["include"]["blocks"] = serde_json::json!(["heading", "code"]);
    spec["format"] = serde_json::json!("markdown");
    spec["max_chars"] = serde_json::json!(10000);
    save_spec(&fixture, &spec);
    rebuild_index(&fixture);

    let full = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(full.status.code(), Some(0));
    let full_text = String::from_utf8(full.stdout).unwrap();
    let prefix = full_text.split_once("\n### code\n").unwrap().0;
    let expected = format!("{prefix}\n[cut: 0 notes and 1 blocks left out]\n");
    spec["max_chars"] = serde_json::json!(expected.chars().count());
    save_spec(&fixture, &spec);

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text, expected);
    assert!(!text.contains("line one"));
    assert!(!text.contains("line two"));
}

#[test]
fn context_limit_too_small_reports_the_required_character_count() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["hops"] = serde_json::json!([]);
    spec["include"]["fields"] = serde_json::json!([]);
    spec["include"]["blocks"] = serde_json::json!(["heading", "task"]);
    spec["max_chars"] = serde_json::json!(10000);
    save_spec(&fixture, &spec);

    let needed_packet = serde_json::json!({
        "context_id":"neighborhood",
        "name":"Neighborhood",
        "notes":[{"path":"Alpha.md","fields":[],"blocks":[]}],
        "left_out":{"notes":0,"blocks":2}
    });
    let needed = format!("{}\n", serde_json::to_string(&needed_packet).unwrap())
        .chars()
        .count();
    assert!(needed > 1);
    spec["max_chars"] = serde_json::json!(needed - 1);
    save_spec(&fixture, &spec);

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("context_limit_too_small"), "{stderr}");
    assert!(stderr.contains(&needed.to_string()), "{stderr}");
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

#[test]
fn context_rejects_same_size_stale_index_when_only_fields_are_included() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["hops"] = serde_json::json!([]);
    spec["include"]["fields"] = serde_json::json!(["status"]);
    spec["include"]["blocks"] = serde_json::json!([]);
    save_spec(&fixture, &spec);

    let path = fixture.vault.join("Alpha.md");
    let before = fs::read(&path).unwrap();
    let edited = String::from_utf8(before.clone())
        .unwrap()
        .replace("status: active", "status: paused");
    assert_eq!(edited.len(), before.len());
    fs::write(&path, edited).unwrap();

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
}

#[test]
fn context_preserves_crlf_unicode_blocks_and_respects_character_limit() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["hops"] = serde_json::json!([]);
    spec["include"]["fields"] = serde_json::json!([]);
    spec["include"]["blocks"] = serde_json::json!(["heading", "task", "code"]);
    spec["max_chars"] = serde_json::json!(10000);
    save_spec(&fixture, &spec);

    let source = "\u{feff}# Café 🫖\r\n\r\n- [ ] action 🧪\r\n\r\n```text\r\ncafé 🫖\r\nsecond line 🧪\r\n```\r\n";
    fs::write(fixture.vault.join("Alpha.md"), source.as_bytes()).unwrap();
    rebuild_index(&fixture);
    let before = fs::read(fixture.vault.join("Alpha.md")).unwrap();

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout.clone()).unwrap();
    let packet = json(&output);
    let blocks = packet["notes"][0]["blocks"].as_array().unwrap();
    assert!(
        blocks
            .iter()
            .any(|block| block["text"].as_str().unwrap().contains("Café 🫖"))
    );
    assert!(
        blocks
            .iter()
            .any(|block| block["text"].as_str().unwrap().contains("action 🧪"))
    );
    assert!(blocks.iter().any(|block| {
        block["kind"] == "code" && block["text"].as_str().unwrap().contains("\r\n")
    }));
    assert_eq!(fs::read(fixture.vault.join("Alpha.md")).unwrap(), before);

    let max_chars = text.chars().count();
    assert!(text.len() > max_chars);
    spec["max_chars"] = serde_json::json!(max_chars);
    save_spec(&fixture, &spec);
    let bounded = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(bounded.status.code(), Some(0));
    assert!(String::from_utf8(bounded.stdout).unwrap().chars().count() <= max_chars);
}

#[test]
fn context_rejects_invalid_utf8_in_selected_blocks_without_rewriting_note_bytes() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["hops"] = serde_json::json!([]);
    spec["include"]["fields"] = serde_json::json!([]);
    spec["include"]["blocks"] = serde_json::json!(["heading"]);
    spec["max_chars"] = serde_json::json!(1000);
    save_spec(&fixture, &spec);

    let invalid_note = b"# Alpha \xff\n";
    fs::write(fixture.vault.join("Alpha.md"), invalid_note).unwrap();
    rebuild_index(&fixture);

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    assert_eq!(
        fs::read(fixture.vault.join("Alpha.md")).unwrap(),
        invalid_note
    );
}

#[test]
fn context_includes_an_empty_note_with_empty_selections() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["hops"] = serde_json::json!([]);
    spec["include"]["fields"] = serde_json::json!([]);
    spec["include"]["blocks"] = serde_json::json!([]);
    spec["max_chars"] = serde_json::json!(1000);
    save_spec(&fixture, &spec);
    fs::write(fixture.vault.join("Empty.md"), []).unwrap();
    rebuild_index(&fixture);

    let output = invoke(&fixture, "neighborhood", "Empty.md");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let packet = json(&output);
    assert_eq!(packet["notes"].as_array().unwrap().len(), 1);
    assert_eq!(packet["notes"][0]["path"], "Empty.md");
    assert_eq!(packet["notes"][0]["fields"], serde_json::json!([]));
    assert_eq!(packet["notes"][0]["blocks"], serde_json::json!([]));
}

#[test]
fn context_rejects_a_missing_start_note() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    fs::remove_file(fixture.vault.join("Alpha.md")).unwrap();

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
}

#[test]
fn context_rejects_a_missing_indexed_neighbor_without_partial_output() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    fs::remove_file(fixture.vault.join("Beta.md")).unwrap();

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn context_rejects_an_unreadable_included_note_without_partial_output() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let path = fixture.vault.join("Alpha.md");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let unreadable = fs::File::open(&path).is_err();
    if !unreadable {
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        return;
    }

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
}

#[test]
fn context_rejects_invalid_declared_json() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    fs::write(&fixture.context, b"{ invalid").unwrap();

    let output = invoke(&fixture, "neighborhood", "Alpha.md");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
}

#[test]
fn concurrent_context_compiles_return_identical_bytes() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);

    let (first, second) = thread::scope(|scope| {
        let first = scope.spawn(|| invoke(&fixture, "neighborhood", "Alpha.md"));
        let second = scope.spawn(|| invoke(&fixture, "neighborhood", "Alpha.md"));
        (first.join().unwrap(), second.join().unwrap())
    });

    assert_eq!(first.status.code(), Some(0));
    assert_eq!(second.status.code(), Some(0));
    assert_eq!(first.stdout, second.stdout);
}

#[test]
fn a_context_lens_adds_inferred_edges_only_when_asked_and_respects_its_hop_limit() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let paths = |lens: Option<serde_json::Value>| {
        let mut spec: serde_json::Value =
            serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
        spec["hops"] = serde_json::json!([{"predicate":"related","dir":"outgoing","depth":1}]);
        if let Some(lens) = lens {
            spec["lens"] = lens;
        }
        save_spec(&fixture, &spec);
        let output = invoke(&fixture, "neighborhood", "Alpha.md");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        json(&output)["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|note| note["path"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    // Stored edges only: the compiled packet is what it was before lenses existed.
    assert_eq!(paths(None), ["Alpha.md", "Beta.md", "Delta.md"]);
    assert_eq!(
        paths(Some(serde_json::json!({"include_inferred": false}))),
        ["Alpha.md", "Beta.md", "Delta.md"]
    );
    // Alpha reaches Gamma through two stored hops, so the transitive edge is one hop away.
    assert_eq!(
        paths(Some(serde_json::json!({"include_inferred": true}))),
        ["Alpha.md", "Beta.md", "Delta.md", "Gamma.md"]
    );
    assert_eq!(
        paths(Some(
            serde_json::json!({"include_inferred": true, "max_inference_hops": 1})
        )),
        ["Alpha.md", "Beta.md", "Delta.md"]
    );
}

#[test]
fn a_context_lens_with_an_unbuilt_key_is_refused() {
    let temp = TestDirectory::new();
    let fixture = fixture(&temp, 12);
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.context).unwrap()).unwrap();
    spec["lens"] = serde_json::json!({"as_of": "2026-01-01"});
    save_spec(&fixture, &spec);
    assert_ne!(
        invoke(&fixture, "neighborhood", "Alpha.md").status.code(),
        Some(0)
    );
}
