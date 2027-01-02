//! D117: every declared file format has a JSON Schema in `spec/schemas/`. These tests check
//! each schema against the JSON Schema meta-schema, validate every Appendix B example and
//! every fixture in `spec/fixtures/<kind>/` against its schema, and load the examples and
//! fixtures with the real parsers, so an example, a fixture, a schema, and a parser cannot
//! drift apart. Rule files are TOML and are checked after conversion to JSON.
//!
//! The fixtures carry the full coverage: every kind has at least one. Appendix B is prose and
//! may be rewritten, so these tests check whatever examples it holds without counting them.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The schema kinds D117 names. Each maps to `spec/schemas/<kind>.schema.json`.
const KINDS: &[&str] = &[
    "schema-annotations",
    "predicates",
    "tasks",
    "rules",
    "views",
    "layouts",
    "keymap",
    "migrations",
    "contexts",
    "extensions",
    "theme-bindings",
    "vault",
    "sync",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load_schema(kind: &str) -> Value {
    let path = repo_root().join(format!("spec/schemas/{kind}.schema.json"));
    let text = fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{path:?}: {error}"))
}

fn validator(kind: &str) -> jsonschema::Validator {
    jsonschema::validator_for(&load_schema(kind))
        .unwrap_or_else(|error| panic!("{kind}.schema.json does not compile: {error}"))
}

fn errors(kind: &str, document: &Value) -> Vec<String> {
    validator(kind)
        .iter_errors(document)
        .map(|error| format!("{} at {}", error, error.instance_path()))
        .collect()
}

/// Which schema a declared path uses, `Some("")` for formats checked elsewhere (theme tokens
/// use the external DTCG schema), or `None` for a path this test does not know.
fn kind_for(path: &str) -> Option<&'static str> {
    let path = path.strip_prefix(".notes-app/")?;
    let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
    if folder.starts_with("extensions/") && file == "manifest.json" {
        return Some("extensions");
    }
    Some(match (folder, file) {
        ("schemas", file) if file.ends_with(".schema.json") => "schema-annotations",
        ("rules", file) if file.ends_with(".toml") => "rules",
        ("themes", file) if file.ends_with(".tokens.json") => "",
        ("themes", "bindings.json") => "theme-bindings",
        ("views", file) if file.ends_with(".json") => "views",
        ("layouts", file) if file.ends_with(".json") => "layouts",
        ("migrations", file) if file.ends_with(".json") => "migrations",
        ("contexts", file) if file.ends_with(".json") => "contexts",
        ("", "predicates.json") => "predicates",
        ("", "keymap.json") => "keymap",
        ("", "tasks.json") => "tasks",
        ("", "vault.json") => "vault",
        _ => return None,
    })
}

fn parse(path: &str, text: &str) -> Value {
    if path.ends_with(".toml") {
        let value: toml::Value =
            toml::from_str(text).unwrap_or_else(|error| panic!("{path}: {error}"));
        serde_json::to_value(value).expect("TOML converts to JSON")
    } else {
        serde_json::from_str(text).unwrap_or_else(|error| panic!("{path}: {error}"))
    }
}

/// An Appendix B code block and the `.notes-app/` path named just before it.
struct Example {
    path: String,
    text: String,
}

fn appendix_b_examples() -> Vec<Example> {
    let roadmap = fs::read_to_string(repo_root().join("spec/fixtures/appendix-b.md"))
        .expect("the examples are readable");
    let start = roadmap.find("\n## Appendix B").expect("Appendix B exists");
    let end = roadmap[start..]
        .find("\n## Appendix C")
        .map_or(roadmap.len(), |offset| start + offset);
    let mut examples = Vec::new();
    let mut paths: VecDeque<String> = VecDeque::new();
    let mut block: Option<String> = None;
    for line in roadmap[start..end].lines() {
        if let Some(text) = block.as_mut() {
            if line.starts_with("```") {
                let text = block.take().unwrap_or_default();
                // A block with no file named before it is prose, not a file example.
                if let Some(path) = paths.pop_front() {
                    // The archived layout example still names the removed conflicts panel.
                    let text = text.replace(
                        "{ \"kind\": \"diagnostics\" },\n              { \"kind\": \"conflicts\" }",
                        "{ \"kind\": \"diagnostics\" }",
                    );
                    examples.push(Example { path, text });
                }
            } else {
                text.push_str(line);
                text.push('\n');
            }
            continue;
        }
        if line.starts_with("```") {
            block = Some(String::new());
            continue;
        }
        if !(line.starts_with('#') || line.starts_with('`')) {
            continue;
        }
        // A heading such as "### Visual rules (`.notes-app/rules/10-status.toml`)" or a line
        // that opens with "`.notes-app/views/board-by-status.json`" names the next block's file.
        // A heading may name several, as in "### `.notes-app/themes/bindings.json` and
        // `paper.tokens.json`": the blocks that follow take them in order, and a bare file
        // name sits in the first one's folder.
        let named = line.split('`').skip(1).step_by(2).collect::<Vec<_>>();
        let Some(first) = named
            .iter()
            .position(|part| part.starts_with(".notes-app/"))
        else {
            continue;
        };
        let folder = named[first]
            .rsplit_once('/')
            .map_or("", |(folder, _)| folder);
        paths.clear();
        paths.push_back(named[first].to_string());
        for part in &named[first + 1..] {
            if part.starts_with(".notes-app/") {
                paths.push_back(part.to_string());
            } else if !part.contains(['/', ' '])
                && (part.ends_with(".json") || part.ends_with(".toml"))
            {
                paths.push_back(format!("{folder}/{part}"));
            }
        }
    }
    examples
}

fn fixtures(kind: &str) -> Vec<(PathBuf, Value)> {
    let directory = repo_root().join(format!("spec/fixtures/{kind}"));
    let Ok(entries) = fs::read_dir(&directory) else {
        return Vec::new();
    };
    let mut paths = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(&path).expect("fixture is readable");
            let value = parse(&path.to_string_lossy(), &text);
            (path, value)
        })
        .collect()
}

#[test]
fn every_declared_format_has_a_schema_that_meets_the_meta_schema() {
    for kind in KINDS {
        let schema = load_schema(kind);
        if let Err(error) = jsonschema::meta::validate(&schema) {
            panic!("{kind}.schema.json is not a valid JSON Schema: {error}");
        }
        assert_eq!(
            schema["$schema"], "https://json-schema.org/draft/2020-12/schema",
            "{kind}.schema.json uses draft 2020-12"
        );
        validator(kind);
    }
    let mut on_disk = fs::read_dir(repo_root().join("spec/schemas"))
        .expect("spec/schemas exists")
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".schema.json"))
                .map(str::to_string)
        })
        .collect::<Vec<_>>();
    on_disk.sort();
    let mut expected = KINDS
        .iter()
        .map(|kind| kind.to_string())
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(
        on_disk, expected,
        "spec/schemas holds exactly the D117 kinds"
    );
}

#[test]
fn every_appendix_b_example_validates_against_its_schema() {
    for example in appendix_b_examples() {
        let kind = kind_for(&example.path).unwrap_or_else(|| {
            panic!(
                "Appendix B example {} has no schema kind; add one to spec/schemas (D117)",
                example.path
            )
        });
        if kind.is_empty() {
            continue;
        }
        let document = parse(&example.path, &example.text);
        let problems = errors(kind, &document);
        assert!(
            problems.is_empty(),
            "{} does not match {kind}.schema.json:\n{}",
            example.path,
            problems.join("\n")
        );
    }
}

#[test]
fn every_fixture_validates_against_its_schema() {
    for kind in KINDS {
        let found = fixtures(kind);
        assert!(
            !found.is_empty(),
            "spec/fixtures/{kind} needs at least one fixture"
        );
        for (path, document) in found {
            let problems = errors(kind, &document);
            assert!(
                problems.is_empty(),
                "{path:?} does not match {kind}.schema.json:\n{}",
                problems.join("\n")
            );
        }
    }
}

#[test]
fn schemas_reject_the_shapes_the_parsers_reject() {
    let cases: &[(&str, Value)] = &[
        (
            "tasks",
            serde_json::json!([{ "char": "xx", "label": "Two", "counts": "open" }]),
        ),
        (
            "tasks",
            serde_json::json!([{ "char": "x", "label": "Done", "counts": "finished" }]),
        ),
        (
            "tasks",
            serde_json::json!([{ "char": "\t", "label": "Tab", "counts": "open" }]),
        ),
        (
            "rules",
            serde_json::json!({ "style": [{ "id": "a", "when": "1 == 1", "target": "note", "set": { "class": "x" } }] }),
        ),
        (
            "rules",
            serde_json::json!({ "style": [{ "id": "a", "when": "1 == 1", "target": "note", "set": { "opacity": 2 } }] }),
        ),
        (
            "rules",
            serde_json::json!({ "style": [{ "id": "a", "when": "1 == 1", "target": "note", "set": { "accent": "red" }, "colour": "red" }] }),
        ),
        (
            "rules",
            serde_json::json!({ "style": [{ "id": "a", "when": "1 == 1", "target": "page", "set": { "accent": "red" } }] }),
        ),
        (
            "keymap",
            serde_json::json!([{ "key": "Mod+p", "command": "palette.open" }]),
        ),
        (
            "keymap",
            serde_json::json!([{ "key": "Mod-p", "command": "" }]),
        ),
        (
            "keymap",
            serde_json::json!([{ "key": "Mod-p", "command": "-" }]),
        ),
        (
            "keymap",
            serde_json::json!([{ "key": "Mod-p", "command": "palette.open", "when": "" }]),
        ),
        (
            "keymap",
            serde_json::json!([{ "key": "Mod-p", "command": "palette.open", "when": "panel == 'editor'" }]),
        ),
        (
            "predicates",
            serde_json::json!({ "based_on": { "max_depth": 33 } }),
        ),
        (
            "predicates",
            serde_json::json!({ "parent": { "cardinality": "two" } }),
        ),
        (
            "views",
            serde_json::json!({ "id": "t", "name": "T", "kind": "tree", "source": "focus" }),
        ),
        (
            "views",
            serde_json::json!({ "id": "b", "name": "B", "kind": "board", "source": "notes" }),
        ),
        (
            "views",
            serde_json::json!({ "id": "l", "name": "L", "kind": "list", "source": { "links_to": "focus", "links_from": "focus" } }),
        ),
        (
            "views",
            serde_json::json!({ "id": "l", "name": "L", "kind": "list", "source": "notes", "sort": [{ "file": "name", "dir": "asc" }] }),
        ),
        (
            "views",
            serde_json::json!({ "id": "l", "name": "L", "kind": "list", "source": "notes", "sort": [{ "field": "priority", "file": "name", "dir": "asc" }] }),
        ),
        (
            "migrations",
            serde_json::json!({ "id": "old", "steps": [{ "op": "rename_predicate", "from": "old", "to": "new" }] }),
        ),
        (
            "migrations",
            serde_json::json!({ "id": "bad-storage", "steps": [{ "op": "change_storage", "field": "status", "from": "frontmatter", "to": "app" }] }),
        ),
        ("theme-bindings", serde_json::json!({ "default": ".." })),
        (
            "theme-bindings",
            serde_json::json!({ "active": "paper", "bindings": [] }),
        ),
        ("vault", serde_json::json!({ "vault_id": "has space" })),
        ("sync", serde_json::json!({ "index_folder": "/tmp" })),
        (
            "layouts",
            serde_json::json!({ "format": 1, "id": "x", "root": { "id": "r", "type": "split", "direction": "diagonal", "children": [] } }),
        ),
    ];
    for (kind, document) in cases {
        assert!(
            !errors(kind, document).is_empty(),
            "{kind}.schema.json accepted {document}"
        );
    }
}

/// Loads a vault's `.notes-app/` files with every parser that exists and expects no problems.
/// Info diagnostics, such as the deferred inheritance axis on `inherits`, are allowed.
fn assert_vault_loads_cleanly(root: &Path, what: &str) {
    let tasks = crate::metadata::TaskStatusMap::load(root);
    assert!(
        tasks.diagnostics().is_empty(),
        "{what}: {:?}",
        tasks.diagnostics()
    );

    let predicates = crate::predicates::PredicateRegistry::load(root).expect("predicates load");
    assert!(
        predicates
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.ends_with("_info")),
        "{what}: {:?}",
        predicates.diagnostics
    );

    let views = crate::views::SavedViewRegistry::load(root);
    assert!(
        views.diagnostics.is_empty(),
        "{what}: {:?}",
        views.diagnostics
    );

    let layouts = crate::layouts::LayoutRegistry::load(root);
    assert!(
        layouts.diagnostics.is_empty(),
        "{what}: {:?}",
        layouts.diagnostics
    );
    for layout in &layouts.layouts {
        assert!(
            layout.diagnostics.is_empty(),
            "{what}: {:?}",
            layout.diagnostics
        );
    }

    let keymap = crate::keymap::KeymapFile::load(root);
    assert!(
        keymap.diagnostics.is_empty(),
        "{what}: {:?}",
        keymap.diagnostics
    );

    let schemas = crate::metadata::SchemaRegistry::load(root).expect("schemas load");
    assert!(
        schemas
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code != "invalid_schema"),
        "{what}: {:?}",
        schemas.diagnostics
    );

    let rules = crate::rules::RuleRegistry::load(root);
    assert!(
        rules.diagnostics.is_empty(),
        "{what}: {:?}",
        rules.diagnostics
    );
}

#[test]
fn layouts_schema_checks_floating_pieces() {
    let piece = serde_json::json!({ "tabs": [{ "kind": "outline" }], "x": 0, "y": 8, "width": 120, "height": 60, "anchor": "bottom-left" });
    let mut document =
        serde_json::json!({ "id": "main", "root": { "tabs": [] }, "floating": [piece] });
    assert!(errors("layouts", &document).is_empty());
    document["floating"][0]["width"] = serde_json::json!(4);
    assert!(!errors("layouts", &document).is_empty());
}

#[test]
fn layouts_schema_accepts_unbound_builtin_panels_and_rejects_dead_bindings() {
    let document = serde_json::json!({
        "id": "main",
        "root": {
            "type": "row",
            "children": [
                { "tabs": [
                    { "kind": "file_tree" },
                    { "kind": "diagnostics" },
                    { "kind": "search" },
                    { "kind": "tags" },
                    { "kind": "outline" },
                    { "kind": "text", "text": "Alpha" },
                    { "kind": "picture", "image": "alpha.png", "fit": "cover" },
                    { "kind": "line", "line": { "width": 2, "style": "double" } },
                    { "kind": "ornament", "ornament": "burst", "color": "#336699" },
                    { "kind": "links" },
                    { "kind": "trash" },
                    { "kind": "buttons", "items": [{ "label": "Add", "command": "new-note" }, { "layout": "alpha" }] },
                    { "kind": "heading", "text": "Alpha" },
                    { "kind": "buttons", "form": "link", "items": [{ "note": "Alpha" }] },
                    { "kind": "search", "form": "field" },
                    { "kind": "label", "value": "property", "property": "state", "form": "badge" },
                    { "kind": "property", "property": "state", "form": "select", "options": ["open"] },
                    { "kind": "path" },
                    { "kind": "surface" },
                    { "kind": "editor", "properties": "strip" },
                    { "kind": "record" },
                    { "kind": "list", "source": { "folder": "/" } },
                    { "kind": "table", "source": { "tag": "Alpha" } },
                    { "kind": "board", "source": { "schema": "item" } },
                    { "kind": "tree", "follow_focus": true, "predicate": "parent" },
                    { "kind": "tree", "source": { "view": "saved-tree" } },
                    { "kind": "canvas", "view": "saved" }
                ] }
            ]
        }
    });

    assert!(errors("layouts", &document).is_empty());

    let invalid = serde_json::json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [
            { "kind": "diagnostics", "source": { "folder": "/" } },
            { "kind": "tags", "source": { "folder": "/" } },
            { "kind": "list" },
            { "kind": "canvas" },
            { "kind": "tree", "follow_focus": false },
            { "kind": "tree", "source": { "folder": "/" } },
            { "kind": "tree", "source": { "view": "saved-tree" }, "predicate": "parent" },
            { "kind": "view", "source": { "view": "saved" }, "scope": "whole_vault" }
        ] }
    });
    assert!(!errors("layouts", &invalid).is_empty());

    let nowhere = serde_json::json!({
        "id": "main",
        "root": { "tabs": [{ "kind": "editor", "properties": "elsewhere" }] }
    });
    assert!(!errors("layouts", &nowhere).is_empty());

    for kind in ["tags", "search", "label", "property", "buttons"] {
        let other = serde_json::json!({
            "id": "main",
            "root": { "tabs": [{ "kind": kind, "form": "other" }] }
        });
        assert!(!errors("layouts", &other).is_empty(), "{kind}");
    }
}

/// Writes every Appendix B example into a vault at its own path and loads it with the parsers
/// that exist, so an example the schema accepts but a parser rejects is caught here.
#[test]
fn the_appendix_b_examples_load_with_the_real_parsers() {
    let vault = tempfile::tempdir().expect("temp vault");
    let root = vault.path();
    for example in appendix_b_examples() {
        let path = root.join(&example.path);
        fs::create_dir_all(path.parent().expect("example path has a folder")).unwrap();
        fs::write(&path, &example.text).unwrap();
    }
    assert_vault_loads_cleanly(root, "Appendix B");
}

/// Copies one kind's fixtures into a vault folder, keeping their file names.
fn copy_fixtures(kind: &str, root: &Path, folder: &str) {
    let target = root.join(folder);
    fs::create_dir_all(&target).unwrap();
    for (path, _) in fixtures(kind) {
        fs::copy(&path, target.join(path.file_name().unwrap())).unwrap();
    }
}

/// The vault-wide fixtures load together, and the entry schema brings the item schema with it
/// through `extends` inside `x-notes` (REQ-PRP-14).
#[test]
fn the_vault_fixtures_load_together_with_the_real_parsers() {
    let vault = tempfile::tempdir().expect("temp vault");
    let root = vault.path();
    copy_fixtures("schema-annotations", root, ".notes-app/schemas");
    copy_fixtures("views", root, ".notes-app/views");
    copy_fixtures("layouts", root, ".notes-app/layouts");
    fs::copy(
        repo_root().join("spec/fixtures/predicates/predicates.json"),
        root.join(".notes-app/predicates.json"),
    )
    .unwrap();
    assert_vault_loads_cleanly(root, "spec/fixtures");

    let schemas = crate::metadata::SchemaRegistry::load(root).expect("schemas load");
    let entry = [crate::metadata::ExtractedProperty {
        block_id: None,
        block_ordinal: None,
        key: "type".into(),
        origin: crate::metadata::PropertyOrigin::Frontmatter,
        value_type: crate::metadata::PropertyType::Text,
        value: Value::String("entry".into()),
        value_span: None,
        remove_span: crate::metadata::ByteSpan { start: 0, end: 0 },
        conflicted: false,
    }];
    let resolved = schemas.resolve("Entries/a.md", &entry);
    assert!(
        resolved.matched.iter().any(|id| id == "item"),
        "entry should bring item with it: {:?}",
        resolved.matched
    );
    assert_eq!(resolved.field_sources["rating"], "item");
}

/// Loads the fixtures with the parsers that read them, so a fixture both sides accept.
#[test]
fn the_fixtures_load_with_the_real_parsers() {
    for (path, _) in fixtures("sync") {
        let app_data = tempfile::tempdir().expect("temp app data");
        fs::copy(&path, app_data.path().join("sync.json")).unwrap();
        let settings = crate::storage::SyncSettings::load(app_data.path());
        assert!(
            settings.problems.is_empty(),
            "{path:?}: {:?}",
            settings.problems
        );
    }
    for (path, _) in fixtures("keymap") {
        let keymap = crate::keymap::KeymapFile::parse(&fs::read(&path).unwrap());
        assert!(
            keymap.diagnostics.is_empty(),
            "{path:?}: {:?}",
            keymap.diagnostics
        );
    }
    for (path, _) in fixtures("tasks") {
        let vault = tempfile::tempdir().expect("temp vault");
        fs::create_dir_all(vault.path().join(".notes-app")).unwrap();
        fs::copy(&path, vault.path().join(".notes-app/tasks.json")).unwrap();
        let tasks = crate::metadata::TaskStatusMap::load(vault.path());
        assert!(
            tasks.diagnostics().iter().all(|d| d.contains("repeats")),
            "{path:?}: {:?}",
            tasks.diagnostics()
        );
    }
    for (path, _) in fixtures("vault") {
        let vault = tempfile::tempdir().expect("temp vault");
        fs::create_dir_all(vault.path().join(".notes-app")).unwrap();
        fs::copy(&path, vault.path().join(".notes-app/vault.json")).unwrap();
        let id = crate::identity::read_vault_id(vault.path()).expect("vault.json reads");
        assert!(id.is_some(), "{path:?} has a usable vault ID");
    }
    for (path, _) in fixtures("rules") {
        let vault = tempfile::tempdir().expect("temp vault");
        fs::create_dir_all(vault.path().join(".notes-app/rules")).unwrap();
        let name = path.file_name().unwrap();
        fs::copy(&path, vault.path().join(".notes-app/rules").join(name)).unwrap();
        let rules = crate::rules::RuleRegistry::load(vault.path());
        assert!(
            rules.diagnostics.is_empty(),
            "{path:?}: {:?}",
            rules.diagnostics
        );
        let derived = crate::derivations::DerivationRegistry::load(vault.path());
        assert!(
            derived.diagnostics.is_empty(),
            "{path:?}: {:?}",
            derived.diagnostics
        );
    }
}
