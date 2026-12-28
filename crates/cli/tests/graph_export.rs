//! `notes graph-export` writes the note graph as csv-edges, Turtle or JSON-LD, reads only an
//! existing index, and never fetches a context (REQ-EXT-11; docs/adr/A013).

use std::fs;
use std::process::{Command, Output};

struct Fixture {
    _temp: tempfile::TempDir,
    vault: std::path::PathBuf,
    index: std::path::PathBuf,
    data: std::path::PathBuf,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    let data = temp.path().join("data");
    let index = data.join("vaults/key/index.sqlite");
    fs::create_dir_all(vault.join(".notes-app/schemes")).unwrap();
    fs::create_dir_all(vault.join(".notes-app/concepts")).unwrap();
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    fs::write(
        vault.join(".notes-app/predicates.json"),
        r#"{"part":{"transitive":true,"max_depth":3}}"#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/schemes/alpha.json"),
        r#"{"title":"Alpha"}"#,
    )
    .unwrap();
    fs::write(
        vault.join(".notes-app/concepts/alpha.ndjson"),
        "{\"id\":\"k1\",\"labels\":[{\"label\":\"Same\"},{\"label\":\"Same\",\"kind\":\"alt\"}]}\n",
    )
    .unwrap();
    for (name, text) in [
        ("A.md", "---\npart: \"[[B]]\"\n---\n"),
        ("B.md", "---\npart: \"[[C]]\"\n---\n"),
        ("C.md", "C\n"),
    ] {
        fs::write(vault.join(name), text).unwrap();
    }
    let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(["index", "rebuild"])
        .arg(&vault)
        .arg("--index")
        .arg(&index)
        .arg("--settings-dir")
        .arg(&data)
        .output()
        .unwrap();
    assert!(
        rebuild.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuild.stderr)
    );
    Fixture {
        _temp: temp,
        vault,
        index,
        data,
    }
}

fn export(f: &Fixture, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("graph-export")
        .arg(&f.vault)
        .arg("--index")
        .arg(&f.index)
        .args(extra)
        .output()
        .unwrap()
}

#[test]
fn csv_edges_lists_stored_edges_and_adds_inferred_ones_on_request() {
    let f = fixture();
    let stored = export(&f, &["--format", "csv-edges"]);
    assert!(stored.status.success());
    assert_eq!(
        String::from_utf8(stored.stdout).unwrap(),
        "predicate,source,target,origin\npart,A.md,B.md,stored\npart,B.md,C.md,stored\n"
    );
    let all = export(&f, &["--format", "csv-edges", "--include-inferred"]);
    assert!(
        String::from_utf8(all.stdout)
            .unwrap()
            .contains("part,A.md,C.md,inferred\n")
    );
}

#[test]
fn turtle_and_json_ld_carry_the_same_edges() {
    let f = fixture();
    // Each note is named by its stored identity, as `trig-1.1` names it.
    let note = |name: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_notes"))
            .args(["note-id"])
            .arg(&f.vault)
            .arg(name)
            .arg("--index")
            .arg(&f.index)
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let id = text
            .lines()
            .find_map(|line| line.strip_prefix("id\t"))
            .unwrap();
        id.split('~').next().unwrap().to_string()
    };
    let (a, b, c) = (note("A.md"), note("B.md"), note("C.md"));
    let turtle = String::from_utf8(export(&f, &["--format", "turtle-1.1"]).stdout).unwrap();
    let mut expected = [
        format!("<urn:notes:note/{a}> <urn:notes:predicate/part> <urn:notes:note/{b}> .\n"),
        format!("<urn:notes:note/{b}> <urn:notes:predicate/part> <urn:notes:note/{c}> .\n"),
    ];
    expected.sort();
    assert_eq!(turtle, expected.concat());
    let ld: serde_json::Value = serde_json::from_slice(
        &export(&f, &["--format", "json-ld-1.1", "--base", "urn:x:"]).stdout,
    )
    .unwrap();
    assert!(
        ld["@graph"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["@id"] == format!("urn:x:note/{a}"))
    );
    assert_eq!(ld["@context"]["part"]["@id"], "urn:x:predicate/part");
}

#[test]
fn a_concept_target_is_not_reported_as_unresolved() {
    let f = fixture();
    let app = f.vault.join(".notes-app");
    fs::create_dir_all(app.join("schemes")).unwrap();
    fs::create_dir_all(app.join("concepts")).unwrap();
    fs::write(app.join("schemes/s.json"), r#"{"title":"S"}"#).unwrap();
    fs::write(
        app.join("concepts/s.ndjson"),
        "{\"id\":\"k1\",\"labels\":[{\"label\":\"K\"}]}\n",
    )
    .unwrap();
    fs::write(app.join("predicates.json"), r#"{"cites":{}}"#).unwrap();
    fs::write(
        f.vault.join("C.md"),
        "[[cites:: s:k1]] [[cites:: s:none]]\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("validate")
        .arg(&f.vault)
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap() + &String::from_utf8(out.stderr).unwrap();
    assert_eq!(text.matches("relation_unresolved").count(), 1, "{text}");
}

#[test]
fn a_local_context_is_embedded_and_a_url_is_refused() {
    let f = fixture();
    let context = f.data.join("ctx.json");
    fs::write(&context, r#"{"@context":{"part":"urn:cached:part"}}"#).unwrap();
    let out = export(
        &f,
        &[
            "--format",
            "json-ld-1.1",
            "--context-file",
            context.to_str().unwrap(),
        ],
    );
    let ld: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(ld["@context"]["part"], "urn:cached:part");

    let refused = export(
        &f,
        &[
            "--format",
            "json-ld-1.1",
            "--context-file",
            "https://schema.org/x.json",
        ],
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("never fetched"));
}

#[test]
fn the_skos_lint_is_opt_in_and_never_changes_the_exit_code() {
    let f = fixture();
    let quiet = export(&f, &["--format", "csv-edges"]);
    assert!(!String::from_utf8_lossy(&quiet.stderr).contains("S13"));
    let linted = export(&f, &["--format", "csv-edges", "--lint", "skos"]);
    assert!(linted.status.success());
    assert!(String::from_utf8_lossy(&linted.stderr).contains("lint\tS13\twarning"));
    let unknown = export(&f, &["--format", "csv-edges", "--lint", "shacl"]);
    assert!(!unknown.status.success());
}

#[test]
fn an_unknown_format_is_a_usage_error() {
    let f = fixture();
    let out = export(&f, &["--format", "rdf-1.2"]);
    assert!(!out.status.success());
}

#[test]
fn a_scheme_rdf_map_sets_predicate_iris_and_drives_the_skos_graph_lint() {
    let f = fixture();
    fs::write(
        f.vault.join(".notes-app/predicates.json"),
        r#"{"part":{"transitive":true,"max_depth":3},"peer":{}}"#,
    )
    .unwrap();
    fs::write(
        f.vault.join(".notes-app/schemes/alpha.json"),
        r#"{"title":"Alpha","rdf_map":{"part":"skos:broader","peer":"skos:related"}}"#,
    )
    .unwrap();
    fs::write(
        f.vault.join("A.md"),
        "---\npart: \"[[B]]\"\npeer: \"[[C]]\"\n---\n",
    )
    .unwrap();
    let rebuild = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(["index", "rebuild"])
        .arg(&f.vault)
        .arg("--index")
        .arg(&f.index)
        .arg("--settings-dir")
        .arg(&f.data)
        .output()
        .unwrap();
    assert!(rebuild.status.success());

    let out = export(&f, &["--format", "turtle-1.1", "--lint", "skos"]);
    assert!(out.status.success());
    let turtle = String::from_utf8(out.stdout).unwrap();
    assert!(turtle.contains("<http://www.w3.org/2004/02/skos/core#broader>"));
    assert!(turtle.contains("<http://www.w3.org/2004/02/skos/core#related>"));
    let lint = String::from_utf8_lossy(&out.stderr);
    assert!(lint.contains("lint\tS27\twarning"), "{lint}");
    assert!(
        lint.contains("lint\tskos_broader_transitive\tinfo"),
        "{lint}"
    );
}

#[test]
fn trig_and_note_id_carry_the_relations_and_an_old_id_still_finds_its_note() {
    let f = fixture();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_notes"))
            .args(args)
            .arg("--index")
            .arg(&f.index)
            .current_dir(&f.vault)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let field = |text: &str, key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(&format!("{key}\t")))
            .unwrap()
            .to_string()
    };
    let before = field(&run(&["note-id", ".", "A.md"]), "id");
    let (stored, relations) = before.split_once('~').unwrap();
    assert_eq!(relations.len(), 16);
    // C states nothing, so its ID is the stored one.
    assert!(!field(&run(&["note-id", ".", "C.md"]), "id").contains('~'));

    fs::write(
        f.vault.join(".notes-app/predicates.json"),
        r#"{"part":{"term":"https://example.invalid/part","graph":"https://example.invalid/g"}}"#,
    )
    .unwrap();
    let after = run(&["note-id", ".", &before]);
    assert_eq!(field(&after, "path"), "A.md");
    let id = field(&after, "id");
    assert!(id.starts_with(stored) && id != before, "{id} {before}");

    let trig = run(&["graph-export", ".", "--format", "trig-1.1"]);
    assert!(trig.contains("<https://example.invalid/g> {"), "{trig}");
    assert!(trig.contains("<https://example.invalid/part>"), "{trig}");
    assert!(trig.contains("#subject> <"), "{trig}");
    let turtle = run(&["graph-export", ".", "--format", "turtle-1.1"]);
    assert!(
        turtle.contains("<https://example.invalid/part>"),
        "{turtle}"
    );
    // Every format names a note alike, base and all.
    for format in ["trig-1.1", "turtle-1.1", "json-ld-1.1"] {
        let out = run(&["graph-export", ".", "--format", format, "--base", "urn:x:"]);
        assert!(
            out.contains(&format!("urn:x:note/{stored}")),
            "{format}: {out}"
        );
        assert!(!out.contains("note/A.md"), "{format}: {out}");
    }
}

#[test]
fn mapping_coverage_prints_gaps_and_writes_nothing() {
    let fixture = fixture();
    let before = (
        fs::read(&fixture.index).unwrap(),
        fs::read(fixture.vault.join("A.md")).unwrap(),
    );
    let output = Command::new(env!("CARGO_BIN_EXE_notes"))
        .arg("mapping-coverage")
        .arg(&fixture.vault)
        .arg("--index")
        .arg(&fixture.index)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "Types without a class: 0 of 0\n\
         Properties without a term: 0 of 0\n\
         Relations without a term: 1 of 1\n  part (2)\n\
         Left out of export\n  Block properties are never exported.\n"
    );
    assert_eq!(fs::read(&fixture.index).unwrap(), before.0);
    assert_eq!(fs::read(fixture.vault.join("A.md")).unwrap(), before.1);
    assert!(!fixture.vault.join(".notes-app/mapping.json").exists());
}
