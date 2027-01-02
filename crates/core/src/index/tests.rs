use super::*;
use crate::metadata::block_fingerprints;
use crate::vault::tests::sample;

#[test]
fn query_filters_compare_whole_numbers_written_as_integers_or_floats() {
    let property = |value: Value| EffectiveProperty {
        key: "fixture_field".into(),
        value_type: crate::metadata::property_type(&value),
        value: Some(value),
        source: None,
        source_block_id: None,
        origin: PropertyOrigin::Frontmatter,
        axis: None,
        inheritance_depth: 0,
        conflicted: false,
        conflict_kind: None,
        diagnostics: Vec::new(),
    };
    let filter = |operator, value: Value| QueryFilter {
        property: "fixture_field".into(),
        operator,
        value: Some(value),
    };
    let float = [property(serde_json::json!(3.0))];
    assert!(query_filters_match(
        &[filter(QueryOperator::Equal, serde_json::json!(3))],
        &float
    ));
    assert!(!query_filters_match(
        &[filter(QueryOperator::NotEqual, serde_json::json!(3))],
        &float
    ));
    let list = [property(serde_json::json!([1.0, 2.0]))];
    assert!(query_filters_match(
        &[filter(QueryOperator::Contains, serde_json::json!(2))],
        &list
    ));
}

#[test]
fn sqlite_version_policy_requires_3_54_1_or_later() {
    for (version, expected) in [
        (3_051_003, false), // 3.51.3 was accepted before INV-IDX-02
        (3_052_000, false), // 3.52.0, withdrawn
        (3_053_000, false), // 3.53.0
        (3_054_000, false), // 3.54.0 is refused
        (3_054_001, true),  // the floor
        (3_055_000, true),  // target
        (3_100_000, true),  // future three-digit 3.x minor
        (4_000_000, true),  // future major release
    ] {
        assert_eq!(sqlite_version_is_supported(version), expected, "{version}");
    }
    assert!(matches!(
        check_sqlite_version(3_052_000, "3.52.0"),
        Err(Error::UnsupportedSqliteVersion(version)) if version == "3.52.0"
    ));
}

#[cfg(unix)]
#[test]
fn storage_location_resolves_missing_paths_through_symlinked_parents() {
    use std::os::unix::fs::symlink;

    let vault = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let vault_alias = outside.path().join("vault");
    symlink(vault.path(), &vault_alias).unwrap();

    let missing = vault_alias.join("資料/index.sqlite");
    let location = inspect_storage_location(&missing, vault.path(), &[]);
    assert!(location.inside_vault);
    assert!(!location.unresolved_symlink);
    assert_eq!(
        location.path,
        vault
            .path()
            .canonicalize()
            .unwrap()
            .join("資料/index.sqlite")
    );
    assert!(!vault.path().join("資料").exists());

    let sync_root = outside.path().join("synced");
    std::fs::create_dir(&sync_root).unwrap();
    let synced_path = sync_root.join("資料/index.sqlite");
    let location =
        inspect_storage_location(&synced_path, vault.path(), std::slice::from_ref(&sync_root));
    assert_eq!(
        location.sync_root,
        Some((
            sync_root.canonicalize().unwrap(),
            "declared in sync.json".into()
        ))
    );

    let broken_alias = outside.path().join("broken");
    symlink(outside.path().join("missing-target"), &broken_alias).unwrap();
    let location = inspect_storage_location(&broken_alias.join("index.sqlite"), vault.path(), &[]);
    assert!(location.unresolved_symlink);
}

#[test]
fn storage_location_normalizes_unresolved_parent_components_before_vault_check() {
    let parent = tempfile::tempdir().unwrap();
    let vault = parent.path().join("vault");
    std::fs::create_dir(&vault).unwrap();
    let missing = parent.path().join("absent/../vault/index.sqlite");

    let location = inspect_storage_location(&missing, &vault, &[]);

    assert!(location.inside_vault);
    assert_eq!(
        location.path,
        vault.canonicalize().unwrap().join("index.sqlite")
    );
    assert!(!parent.path().join("absent").exists());
}

#[test]
fn linked_bundled_sqlite_meets_the_wal_reset_floor() {
    ensure_supported_sqlite_version().unwrap_or_else(|error| {
        panic!(
            "linked SQLite {} is unsupported: {error}",
            rusqlite::version()
        )
    });
}

#[test]
fn rebuilding_with_an_unavailable_note_keeps_its_effective_cache_and_block_identity() {
    let vault_dir = tempfile::tempdir().unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let schemas = vault_dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
            schemas.join("fixture.schema.json"),
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{"entry":{"type":"number","x-notes":{"merge":"min"}}}}"#,
        )
        .unwrap();
    fs::write(
        vault_dir.path().join("A.md"),
        "---\nentry: 1\n---\n## Heading\nentry:: 2\n",
    )
    .unwrap();
    let catalog = Catalog::open(vault_dir.path(), &index_dir.path().join("device.json")).unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
    index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();
    let before = index.reader().unwrap().blocks("A.md").unwrap();
    let block_id = before
        .blocks
        .iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id
        .clone();
    catalog
        .set_app_property(&block_id, "status", Value::from("ready"), &[])
        .unwrap();
    index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();
    let block_id = index
        .reader()
        .unwrap()
        .blocks("A.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id;
    assert!(!block_id.starts_with(crate::catalog::PROVISIONAL_PREFIX));
    let cached_value: f64 = index
        .conn
        .query_row(
            "SELECT value_num FROM cache_effective_properties WHERE scope_id=?1 AND key='entry'",
            [&block_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cached_value, 1.0);

    let mut unavailable = Vault::open(vault_dir.path()).unwrap();
    unavailable.mark_unavailable_for_test("A.md");
    fs::remove_file(vault_dir.path().join("A.md")).unwrap();
    index.rebuild_with_catalog(&unavailable, &catalog).unwrap();

    let after = index.reader().unwrap().blocks("A.md").unwrap();
    assert_eq!(
        after
            .blocks
            .iter()
            .find(|block| block.heading_path.as_deref() == Some("Heading"))
            .unwrap()
            .block
            .block_id,
        block_id
    );
    let retained_value: f64 = index
        .conn
        .query_row(
            "SELECT value_num FROM cache_effective_properties WHERE scope_id=?1 AND key='entry'",
            [&block_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(retained_value, 1.0, "eviction keeps the merged cache row");
    assert_eq!(index.reader().unwrap().note_count().unwrap(), 1);
    assert_eq!(
        catalog.app_property(&block_id, "status").value,
        Some(Value::from("ready"))
    );
    assert!(
        catalog
            .events()
            .iter()
            .all(|event| event.kind != "identity.orphan")
    );
    assert_eq!(
        index
            .reader()
            .unwrap()
            .suggest_links_in_range("A.md", "none", "", 10, &[])
            .unwrap()[0]
            .path,
        "A.md"
    );
    assert!(unavailable.diagnostics().iter().any(|diagnostic| {
        diagnostic.path == "A.md" && diagnostic.kind == DiagnosticKind::FileUnavailable
    }));

    let recovered_walk = Vault::open(vault_dir.path()).unwrap();
    let report = index.sync_with_catalog(&recovered_walk, &catalog).unwrap();
    assert_eq!(report.removed, ["A.md"]);
    assert_eq!(index.reader().unwrap().note_count().unwrap(), 0);
}

#[test]
fn index_and_reader_connections_use_the_safe_sqlite_profile() {
    let dir = sample();
    let (_d, idx) = index_for(&dir);
    let check = |conn: &Connection| {
        let mode: String = conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        let synchronous: i64 = conn
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .unwrap();
        let foreign_keys: i64 = conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        let busy_timeout: i64 = conn
            .pragma_query_value(None, "busy_timeout", |row| row.get(0))
            .unwrap();
        let journal_size_limit: i64 = conn
            .pragma_query_value(None, "journal_size_limit", |row| row.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        assert_eq!(synchronous, 1, "NORMAL");
        assert_eq!(foreign_keys, 1);
        assert_eq!(busy_timeout, BUSY_TIMEOUT.as_millis() as i64);
        assert_eq!(journal_size_limit, JOURNAL_SIZE_LIMIT_BYTES);
    };
    check(&idx.conn);
    let writer_cache_size: i64 = idx
        .conn
        .pragma_query_value(None, "cache_size", |row| row.get(0))
        .unwrap();
    assert_eq!(writer_cache_size, INDEX_CACHE_PAGES);
    let reader = idx.reader().unwrap();
    check(&reader.conn);
    let reader_cache_size: i64 = reader
        .conn
        .pragma_query_value(None, "cache_size", |row| row.get(0))
        .unwrap();
    assert_ne!(reader_cache_size, INDEX_CACHE_PAGES);
}

#[test]
fn index_reader_rejects_a_wal_database_without_schema_even_at_the_current_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.sqlite");
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)
        .unwrap();
    drop(conn);

    let result = IndexReader::open(&path);

    assert!(result.is_err(), "opened a database with no index schema");
}

#[test]
fn index_reader_rejects_a_schema_version_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.sqlite");
    let (index, _) = Index::open(&path).unwrap();
    drop(index);
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", SCHEMA_VERSION - 1)
        .unwrap();
    drop(conn);

    let result = IndexReader::open(&path);

    assert!(
        result.is_err(),
        "opened an index with a stale schema version"
    );
}

#[test]
fn query_cache_tables_use_the_appendix_cache_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.sqlite");
    let (index, _) = Index::open(&path).unwrap();
    let tables = {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT name FROM sqlite_master
                      WHERE type='table' AND name NOT LIKE 'sqlite_%'
                      ORDER BY name",
            )
            .unwrap();
        stmt.query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };

    for expected in [
        "cache_block_ancestry",
        "cache_effective_properties",
        "cache_relation_closure",
        "cache_promoted_edges",
        "cache_relation_edges",
    ] {
        assert!(
            tables.iter().any(|table| table == expected),
            "missing {expected}: {tables:?}"
        );
    }
    let unprefixed = tables
        .iter()
        .filter(|table| table.ends_with("_cache"))
        .collect::<Vec<_>>();
    assert!(
        unprefixed.is_empty(),
        "cache tables must use the Appendix A cache_ prefix: {unprefixed:?}"
    );
}

#[test]
fn a_schema_version_mismatch_drops_the_derived_index_and_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.sqlite");
    {
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!(
            "CREATE TABLE old_layout(value TEXT); \
                 INSERT INTO old_layout VALUES ('value'); \
                 PRAGMA user_version={};",
            SCHEMA_VERSION - 1
        ))
        .unwrap();
    }

    let (index, rebuilt) = Index::open(&path).unwrap();
    let expected = format!(
        "schema version {}, expected {}",
        SCHEMA_VERSION - 1,
        SCHEMA_VERSION
    );
    assert_eq!(rebuilt, Some(expected));
    let old_table_count: i64 = index
        .conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='old_layout'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(old_table_count, 0);
    let version: i64 = index
        .conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    for table in [
        "cache_block_ancestry",
        "cache_effective_properties",
        "cache_relation_closure",
        "cache_promoted_edges",
        "cache_relation_edges",
    ] {
        let count: i64 = index
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                [table],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "rebuilt index is missing {table}");
    }
}

#[test]
fn version_22_cache_tables_are_rebuilt_with_the_prefixed_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.sqlite");
    {
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE block_ancestry_cache(value TEXT);
                 CREATE TABLE effective_properties_cache(value TEXT);
                 CREATE TABLE relation_edges_cache(value TEXT);
                 CREATE TABLE relation_closure_cache(value TEXT);
                 CREATE TABLE promoted_edges_cache(value TEXT);
                 PRAGMA user_version=22;",
        )
        .unwrap();
    }

    let (index, rebuilt) = Index::open(&path).unwrap();

    assert_eq!(
        rebuilt,
        Some(format!("schema version 22, expected {SCHEMA_VERSION}"))
    );
    for table in [
        "block_ancestry_cache",
        "effective_properties_cache",
        "relation_edges_cache",
        "relation_closure_cache",
        "promoted_edges_cache",
    ] {
        let count: i64 = index
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                [table],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "old cache table survived rebuild: {table}");
    }
}

#[test]
fn property_inspector_returns_schema_fields_scopes_and_seed_defaults() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join("A.md"),
        "---\nfixture_class: fixture_value\n---\n\n## Heading\nfixture_field:: 2\n\nText.\n",
    )
    .unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},
              "type":"object",
              "properties":{
                "fixture_field":{"type":"integer","minimum":1,"maximum":5,"default":3,"x-notes":{"widget":"generic_widget"}},
                "entries":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}},
                "app_field":{"type":"string","x-notes":{"storage":"app"}}
              }
            }"#,
        )
        .unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    let device_dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &device_dir.path().join("device.json")).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let note_id = catalog.ensure_note_identity("A.md").unwrap();
    catalog
        .set_app_property(&note_id, "app_field", Value::from("stored"), &[])
        .unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let reader = index.reader().unwrap();

    let file_scope = reader.property_inspector("A.md", None, None).unwrap();
    assert_eq!(file_scope.target, crate::metadata::PropertyTarget::File);
    let selected_field = file_scope
        .fields
        .iter()
        .find(|field| field.key == "fixture_field")
        .unwrap();
    assert_eq!(selected_field.widget.as_deref(), Some("generic_widget"));
    assert_eq!(selected_field.minimum, Some(1.0));
    let entries_field = file_scope
        .fields
        .iter()
        .find(|field| field.key == "entries")
        .unwrap();
    assert_eq!(
        entries_field.items,
        Some(serde_json::json!({
            "type":"string",
            "x-notes":{"kind":"link"}
        }))
    );
    assert_eq!(
        entries_field.relation_cardinality,
        Some(crate::metadata::RelationCardinality::Many)
    );
    assert!(file_scope.properties.iter().any(|property| {
        property.key == "fixture_field"
            && property.value == Some(Value::from(3))
            && property.origin == PropertyOrigin::Default
    }));
    assert!(file_scope.properties.iter().any(|property| {
        property.key == "app_field"
            && property.value == Some(Value::from("stored"))
            && property.origin == PropertyOrigin::Catalog
    }));

    let heading = reader
        .blocks("A.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.kind == "heading")
        .unwrap();
    let selected = reader
        .property_inspector(
            "A.md",
            Some(5),
            Some(crate::metadata::PropertyTarget::Block(
                heading.block.block_id.clone(),
            )),
        )
        .unwrap();
    assert_eq!(selected.breadcrumb.len(), 2);
    assert!(selected.properties.iter().any(|property| {
        property.key == "fixture_field"
            && property.value.as_ref().and_then(Value::as_f64) == Some(2.0)
            && property.source_block_id.as_deref() == Some(heading.block.block_id.as_str())
    }));
}

#[test]
fn property_inspector_exposes_transition_guards_and_required_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
            schemas.join("Alpha.schema.json"),
            r#"{
              "$id":"Alpha",
              "x-notes":{
                "match":[{"property":"fixture_class","equals":"value_item"}],
                "transitions":{
                  "field":"field_status",
                  "edges":[
                    {"from":"value_draft","to":"value_ready","guard":"property(\"field_owner\") != null","require_input":["field_source"]},
                    {"from":"value_ready","to":"value_archived","guard":"backlink_count > 0"}
                  ]
                }
              },
              "properties":{"field_status":{"type":"string"}}
            }"#,
        )
        .unwrap();
    fs::write(
        dir.path().join("item.md"),
        "---\nfixture_class: value_item\nfield_status: value_draft\n---\nItem.\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();

    let inspector = index
        .reader()
        .unwrap()
        .property_inspector_with_context(&vault, "item.md", None, None, "2026-12-08")
        .unwrap();
    assert_eq!(inspector.transitions.len(), 2);
    let first = &inspector.transitions[0];
    assert_eq!(first.schema_id, "Alpha");
    assert_eq!(first.field, "field_status");
    assert!(!first.enabled);
    assert!(first.disabled_reason.is_some());
    assert_eq!(first.require_input, ["field_source"]);
    assert!(!inspector.transitions[1].enabled);
}

#[test]
fn idle_wal_checkpoint_truncates_the_sidecar() {
    let dir = sample();
    let (_d, idx) = index_for(&dir);
    idx.conn
        .execute_batch(
            "CREATE TABLE checkpoint_probe(value); INSERT INTO checkpoint_probe VALUES (1);",
        )
        .unwrap();
    let wal_path = idx.path.with_extension("sqlite-wal");
    assert!(fs::metadata(&wal_path).unwrap().len() > 0);

    assert!(idx.checkpoint_wal_if_idle().unwrap());
    assert_eq!(fs::metadata(wal_path).unwrap().len(), 0);
}

fn index_for(dir: &tempfile::TempDir) -> (tempfile::TempDir, Index) {
    let idx_dir = tempfile::tempdir().unwrap();
    let (idx, rebuilt) = Index::open(&idx_dir.path().join("v.sqlite")).unwrap();
    assert!(rebuilt.is_none());
    let _ = dir;
    (idx_dir, idx)
}

/// Stage 0 baseline: readers are opened read-only, so a query connection can never
/// write the index, whatever it is asked.
#[test]
fn reader_connection_cannot_write() {
    let dir = sample();
    let (_d, mut idx) = index_for(&dir);
    idx.rebuild(&Vault::open(dir.path()).unwrap()).unwrap();
    let reader = idx.reader().unwrap();
    let err = reader.conn.execute("DELETE FROM files", []).unwrap_err();
    assert!(err.to_string().contains("readonly"), "{err}");
    assert!(reader.note_count().unwrap() > 0);
}

#[test]
fn sync_adds_changes_renames_and_removes() {
    let dir = sample();
    let (_d, mut idx) = index_for(&dir);
    let r = idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(r.added.len(), 4);
    assert_eq!(
        idx.reader().unwrap().search("entry", 10).unwrap().len(),
        3,
        "two Entry notes by title, and 'see [[Entry]]'"
    );

    // Nothing changed: nothing is read again.
    let r = idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert!(r.is_empty() && r.unchanged == 4, "{r:?}");

    fs::write(dir.path().join("A note.md"), "# A\nnew words about gardens").unwrap();
    fs::rename(
        dir.path().join("Group/Entry.md"),
        dir.path().join("Group/Entry-next.md"),
    )
    .unwrap();
    fs::remove_file(dir.path().join("Group/Archive/Entry.md")).unwrap();
    let r = idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(
        r.changed.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(),
        ["A note.md"]
    );
    assert_eq!(
        r.renamed,
        [(
            "Group/Entry.md".to_string(),
            "Group/Entry-next.md".to_string()
        )]
    );
    assert_eq!(r.removed, ["Group/Archive/Entry.md"]);
    assert_eq!(
        idx.reader().unwrap().search("gardens", 10).unwrap(),
        ["A note.md"]
    );
    assert_eq!(
        idx.reader().unwrap().search("entry", 10).unwrap(),
        ["Group/Entry-next.md", "b note.md"]
    );
    assert_eq!(idx.reader().unwrap().note_count().unwrap(), 3);
}

#[test]
fn rename_keeps_the_note_identity() {
    let dir = sample();
    let (_d, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let id_of = |idx: &Index, p: &str| -> String {
        idx.conn
            .query_row("SELECT file_id FROM files WHERE path=?1", [p], |r| r.get(0))
            .unwrap()
    };
    let before = id_of(&idx, "Group/Entry.md");
    fs::rename(
        dir.path().join("Group/Entry.md"),
        dir.path().join("Moved.md"),
    )
    .unwrap();
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(id_of(&idx, "Moved.md"), before);
}

#[test]
fn queries_cannot_inject_fts_syntax() {
    let dir = sample();
    let (_d, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    for q in [
        "\"",
        "NOT",
        "a OR",
        "*",
        "entry)",
        "-",
        "title:entry",
        "NEAR(a b)",
    ] {
        idx.reader()
            .unwrap()
            .search(q, 10)
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }
}

#[test]
fn fts_results_match_a_reference_token_prefix_scan() {
    let (dir, _index_dir, index) = indexed(&[
        ("one.md", "Marble observatory records."),
        ("two.md", "Observatory marble notes."),
        ("three.md", "Marbling observation notes."),
        ("four.md", "Marble field notes."),
    ]);
    let terms = ["mar", "obs"];
    let reader = index.reader().unwrap();
    let actual = reader
        .search("mar obs", 20)
        .unwrap()
        .into_iter()
        .collect::<HashSet<_>>();
    let vault = Vault::open(dir.path()).unwrap();
    let expected = vault
        .notes()
        .filter_map(|entry| {
            let (file, _) = vault.read_note_lossy(&entry.path).ok()?;
            let text = file.text()?;
            let tokens = text
                .split(|character: char| !character.is_alphanumeric())
                .filter(|token| !token.is_empty())
                .map(str::to_lowercase)
                .collect::<Vec<_>>();
            terms
                .iter()
                .all(|term| tokens.iter().any(|token| token.starts_with(term)))
                .then_some(entry.path.clone())
        })
        .collect::<HashSet<_>>();
    assert_eq!(actual, expected);
}

#[test]
fn backlinks_resolve_names_fragments_and_markdown_targets() {
    let dir = sample();
    fs::write(
        dir.path().join("Other.md"),
        "See [[Entry#Section]], [explicit](Group/Entry.md), and [[Missing]].\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();

    let backlinks = index
        .reader()
        .unwrap()
        .backlinks(&vault, "Group/Entry.md")
        .unwrap();
    let got: Vec<_> = backlinks
        .iter()
        .map(|link| (link.source_path.as_str(), link.target.as_str(), link.line))
        .collect();
    assert_eq!(
        got,
        [
            ("Other.md", "Entry#Section", 1),
            ("Other.md", "Group/Entry.md", 1),
            ("b note.md", "Entry", 2),
        ]
    );
}

#[test]
fn outgoing_links_name_the_note_and_mark_the_missing_ones() {
    let dir = sample();
    fs::write(
        dir.path().join("Other.md"),
        "See [[Entry#Section]] and [[Missing|one]].\n\n[more](Release%201.2) ![[gone.png]] [[ref:work/article]] [[Other]] [site](https://example.com)\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();

    let links = index
        .reader()
        .unwrap()
        .outgoing(&vault, "Other.md")
        .unwrap();
    let got: Vec<_> = links
        .iter()
        .map(|link| (link.path.as_str(), link.missing, link.line))
        .collect();
    assert_eq!(
        got,
        [
            ("Group/Entry.md", false, 1),
            ("Missing.md", true, 1),
            ("Release 1.2.md", true, 3),
        ]
    );
}

#[test]
fn typed_queries_filter_pages_and_evaluate_schema_formulas_and_relations() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id": "fixture",
              "x-notes": {"match": [{"property": "fixture_class", "equals": "fixture_value"}]},
              "properties": {
                "fixture_state": {"type": "string"},
                "field_value": {"type": "number", "minimum": 3},
                "edge_a": {"type": "string", "x-notes": {"kind": "link"}},
                "edge_b": {"type": "array", "items": {"type": "string", "x-notes": {"kind": "link"}}},
                "derived_value": {"type": "number", "x-notes": {"formula": "property(\"field_value\") * 2"}},
                "degree_value": {"type": "number", "x-notes": {"formula": "in_degree_distinct"}},
                "task_total": {"type": "number", "x-notes": {"formula": "task_count"}},
                "completed_total": {"type": "number", "x-notes": {"formula": "completed_task_count"}},
                "task_ratio": {"type": "number", "x-notes": {"formula": "task_progress"}},
                "incoming_links": {"type": "number", "x-notes": {"formula": "backlink_count"}},
                "diagnostic_total": {"type": "number", "x-notes": {"formula": "diagnostic_count"}}
              }
            }"#,
        )
        .unwrap();
    fs::write(
            dir.path().join("Dependent.md"),
            "---\nfixture_class: fixture_value\nfixture_state: active\nfield_value: 2\nedge_a: \"[[Root]]\"\nedge_b:\n  - \"[[Root]]\"\n---\nDependent note.\n",
        )
        .unwrap();
    fs::write(
            dir.path().join("Root.md"),
            "---\nfixture_class: fixture_value\nfixture_state: active\nfield_value: 5\n---\nRoot note.\n\n- [x] Complete\n- [ ] Pending\n",
        )
        .unwrap();
    fs::write(dir.path().join("Reference.md"), "See [[Root]].\n").unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let request = QueryRequest {
        scope: QueryScope::Notes,
        filters: vec![QueryFilter {
            property: "fixture_state".into(),
            operator: QueryOperator::Equal,
            value: Some(Value::String("active".into())),
        }],
        formula_ids: vec![
            "derived_value".into(),
            "degree_value".into(),
            "task_total".into(),
            "completed_total".into(),
            "task_ratio".into(),
            "incoming_links".into(),
            "diagnostic_total".into(),
        ],
        cursor: None,
        page_size: 1,
        today: "2026-12-07".into(),
        note: None,
    };
    let first = reader.query(&vault, &request).unwrap();
    assert_eq!(first.rows.len(), 1);
    assert_eq!(first.rows[0].note, "Dependent.md");
    assert_eq!(
        first.rows[0].formulas["task_ratio"].value,
        FormulaValue::Null
    );
    assert_eq!(
        first.rows[0].formulas["task_ratio"].diagnostics[0].severity,
        FormulaSeverity::Info
    );
    assert_eq!(
        first.rows[0].formulas["diagnostic_total"].value,
        FormulaValue::Number(1.0)
    );
    let cursor = first.next_cursor.clone().expect("second page");
    let second = reader
        .query(
            &vault,
            &QueryRequest {
                cursor: Some(cursor),
                page_size: 10,
                ..request
            },
        )
        .unwrap();
    assert_eq!(second.rows.len(), 1);
    let root = second
        .rows
        .iter()
        .find(|row| row.note == "Root.md")
        .expect("root query row");
    assert_eq!(
        root.formulas["derived_value"].value,
        FormulaValue::Number(10.0)
    );
    assert_eq!(
        root.formulas["degree_value"].value,
        FormulaValue::Number(2.0)
    );
    assert_eq!(root.formulas["task_total"].value, FormulaValue::Number(2.0));
    assert_eq!(
        root.formulas["completed_total"].value,
        FormulaValue::Number(1.0)
    );
    assert_eq!(root.formulas["task_ratio"].value, FormulaValue::Number(0.5));
    assert_eq!(
        root.formulas["incoming_links"].value,
        FormulaValue::Number(1.0)
    );
    assert_eq!(
        root.formulas["diagnostic_total"].value,
        FormulaValue::Number(0.0)
    );
}

#[test]
fn open_tasks_are_not_undeclared_with_or_without_a_status_file() {
    let undeclared = |declared: Option<&str>| {
        let dir = tempfile::tempdir().unwrap();
        if let Some(declared) = declared {
            fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
            fs::write(dir.path().join(".notes-app/tasks.json"), declared).unwrap();
        }
        fs::write(
            dir.path().join("Tasks.md"),
            "- [ ] One\n- [x] Two\n- [/] Three\n",
        )
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let (_index_dir, mut index) = index_for(&dir);
        index.sync(&vault).unwrap();
        let mut found = index
            .reader()
            .unwrap()
            .diagnostics()
            .unwrap()
            .into_iter()
            .filter(|d| d.kind == DiagnosticKind::UndeclaredTaskStatus)
            .map(|d| d.message)
            .collect::<Vec<_>>();
        found.sort();
        found
    };
    // The code fallback: x or X is complete and every other character is open (D53).
    assert!(undeclared(None).is_empty());
    // A declared file: a space is the open status, never undeclared.
    let found = undeclared(Some(r#"[{"char":"x","label":"Done","counts":"complete"}]"#));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("'/'"), "{found:?}");
}

#[test]
fn declared_task_statuses_drive_rollups_diagnostics_and_reload() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/tasks.json"),
        r#"[
              {"char":"?","label":"Open","counts":"open"},
              {"char":"!","label":"Finished","counts":"complete"},
              {"char":"~","label":"Cancelled","counts":"excluded"}
            ]"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Tasks.md"),
        "- [?] One\n- [!] Two\n- [~] Three\n- [x] Undeclared\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();

    let rollup = |index: &Index| {
        index
            .conn
            .query_row(
                "SELECT task_count,completed_task_count,task_progress
                     FROM file_task_rollup r JOIN files f ON f.file_id=r.file_id
                     WHERE f.path='Tasks.md'",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<f64>>(2)?,
                    ))
                },
            )
            .unwrap()
    };
    assert_eq!(rollup(&index), (3, 1, Some(1.0 / 3.0)));
    let reader = index.reader().unwrap();
    assert!(reader.diagnostics().unwrap().iter().any(|diagnostic| {
        diagnostic.path == "Tasks.md" && diagnostic.kind == DiagnosticKind::UndeclaredTaskStatus
    }));
    let inspector = reader.property_inspector("Tasks.md", None, None).unwrap();
    assert!(inspector.task_statuses.iter().any(|status| {
        status.character == "~"
            && status.label == "Cancelled"
            && status.counts == crate::metadata::TaskStatusCounts::Excluded
    }));
    drop(reader);

    fs::write(
        dir.path().join(".notes-app/tasks.json"),
        r#"[
              {"char":"?","label":"Open","counts":"complete"},
              {"char":"!","label":"Finished","counts":"complete"},
              {"char":"~","label":"Cancelled","counts":"excluded"}
            ]"#,
    )
    .unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(rollup(&index), (3, 2, Some(2.0 / 3.0)));
}

#[test]
fn saved_views_filter_sort_group_and_page_without_sending_query_text_from_host() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::create_dir_all(dir.path().join("Group")).unwrap();
    fs::write(
        dir.path().join("Group/A.md"),
        "---\nfield_state: open\nfield_rank: 2\n---\nA.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Group/B.md"),
        "---\nfield_state: open\nfield_rank: 1\n---\nB.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Group/Closed.md"),
        "---\nfield_state: done\nfield_rank: 0\n---\nClosed.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/views/open.json"),
        r#"{
              "id":"open","name":"Open items","kind":"board",
              "source":{"folder":"Group/**","where":"property(\"field_state\") == \"open\""},
              "fields":["field_state","field_rank"],"group_by":"field_state",
              "sort":[{"field":"field_rank","dir":"asc"}]
            }"#,
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let first = reader
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "open".into(),
                focused_note: None,
                cursor: None,
                page_size: 1,
                today: "2026-12-07".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();
    assert_eq!(first.page.rows.len(), 1);
    assert_eq!(first.page.rows[0].note, "Group/B.md");
    assert_eq!(first.page.next_cursor.as_deref(), Some("Group/B.md"));
    assert_eq!(first.groups.len(), 1);
    assert_eq!(first.groups[0].value, Some(Value::String("open".into())));

    let second = reader
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "open".into(),
                focused_note: None,
                cursor: first.page.next_cursor,
                page_size: 1,
                today: "2026-12-07".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();
    assert_eq!(second.page.rows[0].note, "Group/A.md");
    assert!(second.page.next_cursor.is_none());

    // A plain folder name selects the notes beneath it, not only a file of that name.
    fs::write(
        dir.path().join("Other.md"),
        "---\nfield_state: open\n---\nOther.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/views/plain.json"),
        r#"{"id":"plain","name":"Plain","kind":"list","source":{"folder":"Group"}}"#,
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    index.sync(&vault).unwrap();
    let plain = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "plain".into(),
                focused_note: None,
                cursor: None,
                page_size: 10,
                today: "2026-12-07".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();
    let notes = plain
        .page
        .rows
        .iter()
        .map(|row| row.note.as_str())
        .collect::<Vec<_>>();
    assert_eq!(notes, ["Group/A.md", "Group/B.md", "Group/Closed.md"]);
}

#[test]
fn graph_view_returns_edges_between_matching_rows_across_pages() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"relation":{}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nrelation: \"[[Bravo]]\"\n---\nAlpha.\n",
    )
    .unwrap();
    fs::write(dir.path().join("Bravo.md"), "Bravo.\n").unwrap();
    fs::write(
        dir.path().join(".notes-app/views/graph.json"),
        r#"{
              "id":"graph","name":"Graph","kind":"graph","source":"notes",
              "edge_predicates":["relation"]
            }"#,
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let result = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "graph".into(),
                focused_note: None,
                cursor: None,
                page_size: 1,
                today: "2026-12-14".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();

    assert_eq!(result.page.rows.len(), 1);
    assert_eq!(result.edges.len(), 1);
    assert_eq!(result.edges[0].predicate, "relation");
    assert_eq!(result.edges[0].origins, ["authored"]);

    assert!(matches!(
        index.reader().unwrap().run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "graph".into(),
                focused_note: None,
                cursor: None,
                page_size: 1001,
                today: "2026-12-14".into(),
                view: None,
                overrides: None,
            },
        ),
        Err(Error::InvalidQuery(_))
    ));
}

#[test]
fn graph_view_excludes_edges_with_endpoints_outside_its_filtered_rows() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::create_dir_all(dir.path().join("Group")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"relation":{}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Group/Alpha.md"),
        "---\nrelation: \"[[Bravo]]\"\n---\nAlpha.\n",
    )
    .unwrap();
    fs::write(dir.path().join("Group/Bravo.md"), "Bravo.\n").unwrap();
    fs::write(
        dir.path().join("Outside.md"),
        "---\nrelation: \"[[Group/Alpha]]\"\n---\nOutside.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/views/graph.json"),
        r#"{
              "id":"graph","name":"Graph","kind":"graph",
              "source":{"folder":"Group"},"edge_predicates":["relation"]
            }"#,
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let result = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "graph".into(),
                focused_note: None,
                cursor: None,
                page_size: 1,
                today: "2026-12-14".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();

    assert_eq!(result.page.rows.len(), 1);
    assert_eq!(result.edges.len(), 1);
    assert_eq!(result.edges[0].source, "Group/Alpha.md");
    assert_eq!(result.edges[0].target, "Group/Bravo.md");
}

#[test]
fn in_memory_panel_defaults_keep_intrinsic_fields_typed_and_refresh_modified_stat() {
    let dir = tempfile::tempdir().unwrap();
    let schema_dir = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schema_dir).unwrap();
    fs::write(
        schema_dir.join("shared.schema.json"),
        r#"{
              "$id":"shared_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "required":["field_required"],
              "properties":{
                "field_required":{"type":"string"},
                "name":{"type":"string"},
                "field_optional":{"type":"string"},
                "field_object":{"type":"object"},
                "field_list_objects":{"type":"array","items":{"type":"object"}},
                "field_list":{"type":"array","items":{"type":"string"}},
                "field_rank":{"type":"number"}
              }
            }"#,
    )
    .unwrap();
    fs::create_dir_all(dir.path().join("Alpha")).unwrap();
    fs::create_dir_all(dir.path().join("Bravo")).unwrap();
    fs::write(
            dir.path().join("Alpha/Bravo.md"),
            "---\nfield_required: one\nname: property name\nfield_optional: text\nfield_list: [one]\nfield_rank: 1\n---\n",
        )
        .unwrap();
    fs::write(
            dir.path().join("Bravo/Alpha.md"),
            "---\nfield_required: two\nname: other property name\nfield_optional: text\nfield_list: [two]\nfield_rank: 2\n---\n",
        )
        .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let panel_view = |kind| crate::views::SavedViewSpec {
        id: "panel".into(),
        name: "item".into(),
        kind,
        source: crate::views::SavedViewSource::Selector(crate::views::SavedViewSelector {
            scope: Some(QueryScope::Notes),
            schema: None,
            folder: Some("/".into()),
            tag: None,
            links_to: None,
            links_from: None,
            expression: None,
        }),
        fields: Vec::new(),
        sort: Vec::new(),
        group_by: None,
        column_field: None,
        tree: None,
        edge_predicates: Vec::new(),
        rules: Vec::new(),
        on_drop: None,
        on_connect: None,
        lens: None,
        canvas: crate::graph::GraphCanvas::default(),
    };
    let request = |view| crate::views::SavedViewRequest {
        id: "panel".into(),
        focused_note: None,
        cursor: None,
        page_size: 10,
        today: "2026-12-09".into(),
        view: Some(view),
        overrides: None,
    };
    let reader = index.reader().unwrap();
    let table = reader
        .run_saved_view(
            &vault,
            &request(panel_view(crate::views::SavedViewKind::Table)),
        )
        .unwrap();
    use crate::views::{IntrinsicFileField as File, SavedViewField as Field};
    assert_eq!(
        table.fields,
        vec![
            Field::File { file: File::Name },
            Field::File { file: File::Path },
            Field::File {
                file: File::Modified
            },
            Field::Property("field_required".into()),
            Field::Property("name".into()),
            Field::Property("field_optional".into()),
            Field::Property("field_list".into()),
        ]
    );
    assert_eq!(table.default_fields, table.fields);
    assert_eq!(
        table.available_fields,
        vec![
            "field_required",
            "name",
            "field_optional",
            "field_object",
            "field_list_objects",
            "field_list",
            "field_rank",
        ]
    );
    assert_eq!(table.page.rows[0].note, "Bravo/Alpha.md");
    assert!(table.page.rows.iter().all(|row| row.modified.is_some()));
    let name_property = table.page.rows[0]
        .properties
        .iter()
        .find(|property| property.key == "name")
        .unwrap();
    assert_eq!(
        name_property.value,
        Some(Value::String("other property name".into()))
    );
    assert_ne!(
        table.fields[0],
        Field::Property("name".into()),
        "the intrinsic field must not collide with a declared property of the same name"
    );

    let first_modified = table.page.rows[1].modified.unwrap();
    let path = dir.path().join("Alpha/Bravo.md");
    // Windows requires write access on the handle used to update file metadata.
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    file.set_times(std::fs::FileTimes::new().set_modified(later))
        .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    index.sync(&vault).unwrap();
    let updated = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &request(panel_view(crate::views::SavedViewKind::Table)),
        )
        .unwrap();
    assert!(updated.page.rows[1].modified.unwrap() > first_modified);

    fs::write(
            schema_dir.join("second.schema.json"),
            r#"{"$id":"second_schema","x-notes":{"match":[{"folder":"**"}]},"properties":{"field_second":{"type":"string"}}}"#,
        )
        .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    index.sync(&vault).unwrap();
    let mixed = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &request(panel_view(crate::views::SavedViewKind::Table)),
        )
        .unwrap();
    assert_eq!(
        mixed.fields,
        vec![
            Field::File { file: File::Name },
            Field::File { file: File::Path },
            Field::File {
                file: File::Modified
            },
        ]
    );
    assert_eq!(mixed.default_fields, mixed.fields);
    assert!(
        mixed
            .available_fields
            .iter()
            .any(|field| field == "field_second")
    );
    assert!(
        mixed
            .available_fields
            .iter()
            .any(|field| field == "field_object")
    );
    let list = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &request(panel_view(crate::views::SavedViewKind::List)),
        )
        .unwrap();
    assert_eq!(list.fields, vec![Field::File { file: File::Name }]);
}

#[test]
fn saved_tree_view_expands_a_focused_note_through_declared_inverse_edges() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"fixture_parent":{"inverse":"fixture_children","cardinality":"one"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Root.md"), "Root.\n").unwrap();
    fs::write(
        dir.path().join("A.md"),
        "---\nfixture_parent: \"[[Root]]\"\n---\nA.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("B.md"),
        "---\nfixture_parent: \"[[Root]]\"\n---\nB.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/views/tree.json"),
        r#"{
              "id":"tree","name":"Tree","kind":"tree","source":"focus",
              "tree":{"predicate":"fixture_children","dir":"outgoing","depth":2}
            }"#,
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let result = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "tree".into(),
                focused_note: Some("Root.md".into()),
                cursor: None,
                page_size: 10,
                today: "2026-12-07".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();
    let paths = result
        .page
        .rows
        .iter()
        .map(|row| row.note.as_str())
        .collect::<HashSet<_>>();
    assert_eq!(paths, HashSet::from(["Root.md", "A.md", "B.md"]));
    assert_eq!(result.edges.len(), 2);
    assert!(
        result
            .edges
            .iter()
            .all(|edge| edge.predicate == "fixture_children" && edge.origins == ["authored"])
    );

    let first_page = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "tree".into(),
                focused_note: Some("Root.md".into()),
                cursor: None,
                page_size: 1,
                today: "2026-12-07".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();
    assert_eq!(first_page.page.rows[0].note, "Root.md");
    assert!(first_page.page.next_cursor.is_some());
    assert_eq!(first_page.edges.len(), 2);

    let second_page = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "tree".into(),
                focused_note: Some("Root.md".into()),
                cursor: first_page.page.next_cursor,
                page_size: 1,
                today: "2026-12-07".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();
    assert_eq!(second_page.page.rows[0].note, "A.md");
    assert_eq!(second_page.edges.len(), 1);
    assert_eq!(second_page.edges[0].source, "Root.md");
    assert_eq!(second_page.edges[0].target, "A.md");
}

#[test]
fn declared_predicates_build_inverse_closure_and_non_blocking_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id": "fixture_schema",
              "x-notes": {"match": [{"property":"fixture_class","equals":"fixture_value"}]},
              "properties": {
                "fixture_class": {"type":"string"},
                "relation_a": {"type":"string","x-notes":{"kind":"link"}},
                "relation_list": {"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}},
                "untyped_relation": {"type":"string","x-notes":{"kind":"link"}},
                "reach_count": {"type":"number","x-notes":{"formula":"count(ancestors(\"relation_a\") where property(\"fixture_class\") == \"fixture_value\")"}},
                "reverse_count": {"type":"number","x-notes":{"formula":"count(ancestors(\"relation_b\") where property(\"fixture_class\") == \"fixture_value\")"}},
                "diagnostic_total": {"type":"number","x-notes":{"formula":"diagnostic_count"}}
              }
            }"#,
        )
        .unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{
              "relation_a": {"inverse":"relation_b","transitive":true,"max_depth":2,"acyclic":true,"domain":["fixture_schema"],"range":["fixture_schema"]},
              "relation_list": {"cardinality":"one"}
            }"#,
        )
        .unwrap();
    fs::write(
            dir.path().join("A.md"),
            "---\nfixture_class: fixture_value\nrelation_a: \"[[B]]\"\nrelation_list: [\"[[B]]\", \"[[C]]\"]\nuntyped_relation: \"[[B]]\"\n---\n",
        )
        .unwrap();
    fs::write(
        dir.path().join("B.md"),
        "---\nfixture_class: fixture_value\nrelation_a: \"[[C]]\"\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("C.md"),
        "---\nfixture_class: fixture_value\nrelation_a: \"[[A]]\"\n---\n",
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let page = reader
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec![
                    "reach_count".into(),
                    "reverse_count".into(),
                    "diagnostic_total".into(),
                ],
                cursor: None,
                page_size: 10,
                today: "2026-12-07".into(),
                note: None,
            },
        )
        .unwrap();
    let a = page.rows.iter().find(|row| row.note == "A.md").unwrap();
    assert_eq!(a.formulas["reach_count"].value, FormulaValue::Number(2.0));
    assert_eq!(a.formulas["reverse_count"].value, FormulaValue::Number(2.0));
    assert_eq!(
        a.formulas["diagnostic_total"].value,
        FormulaValue::Number(4.0)
    );
    assert!(a.properties.iter().any(|property| {
        property.key == "relation_a"
            && property
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "relation_cycle")
    }));
    assert!(a.properties.iter().any(|property| {
        property.key == "relation_list"
            && property
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "relation_cardinality")
    }));
    let b = page.rows.iter().find(|row| row.note == "B.md").unwrap();
    assert!(b.properties.iter().any(|property| {
        property.key == "relation_b"
            && property.origin == PropertyOrigin::Virtual
            && property.value == Some(serde_json::json!(["[[A]]"]))
    }));
    assert!(b.properties.iter().any(|property| {
        property.key == "untyped_relation"
            && property.origin == PropertyOrigin::Virtual
            && property.value == Some(serde_json::json!(["[[A]]"]))
    }));
}

#[test]
fn relational_collections_and_nearest_use_declared_predicates_and_schema_binding() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}],"children":"relation_a"},
              "properties":{
                "fixture_value":{"type":"string"},
                "relation_a":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}},
                "incoming_total":{"type":"number","x-notes":{"formula":"incoming_count(\"relation_a\")"}},
                "outgoing_total":{"type":"number","x-notes":{"formula":"outgoing_count(\"relation_a\")"}},
                "incoming_yes":{"type":"number","x-notes":{"formula":"count(incoming(\"relation_a\") where property(\"fixture_value\") == \"yes\")"}},
                "outgoing_values":{"type":"number","x-notes":{"formula":"count(outgoing(\"relation_a\") where property(\"fixture_value\") == \"left\" or property(\"fixture_value\") == \"right\")"}},
                "children_total":{"type":"number","x-notes":{"formula":"relational_child_count"}},
                "children_yes":{"type":"number","x-notes":{"formula":"count(relational_children where property(\"fixture_value\") == \"yes\")"}},
                "nearest_value":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"fixture_value\")"}},
                "nearest_default":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_default\")"}},
                "nearest_derived":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_derived\")"}},
                "nearest_virtual":{"type":"array","items":{"type":"string"},"x-notes":{"formula":"nearest(\"relation_a\", \"inverse_a\")"}},
                "nearest_app":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_app\")"}},
                "field_default":{"type":"string","default":"value_seed"},
                "field_app":{"type":"string","x-notes":{"storage":"app"}},
                "relation_a":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}},"x-notes":{"mirror":"inverse_a"}}
              }
            }"#,
        )
        .unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"relation_a":{"transitive":true,"max_depth":3}}"#,
    )
    .unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/derive.toml"),
            "[[derive]]\nid = 'derive_value'\nwhen = 'property(\"fixture_value\") == \"target\"'\nset = { field_derived = 'value_derived' }\n",
        )
        .unwrap();
    fs::write(
        dir.path().join("Target.md"),
        "---\nfixture_value: target\nrelation_a: [\"[[Left]]\", \"[[Right]]\"]\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Child.md"),
        "---\nfixture_value: yes\nrelation_a: \"[[Target]]\"\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Leaf.md"),
        "---\nfixture_value: yes\nrelation_a: \"[[Target]]\"\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Left.md"),
        "---\nfixture_value: left\nfield_default: value_asserted\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Right.md"),
        "---\nfixture_value: right\n---\n",
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let catalog_state = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &catalog_state.path().join("device.json")).unwrap();
    let note_id = catalog.ensure_note_identity("Target.md").unwrap();
    catalog
        .set_app_property(
            &note_id,
            "field_app",
            Value::String("value_app".into()),
            &[],
        )
        .unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let page = index
        .reader()
        .unwrap()
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec![
                    "incoming_total".into(),
                    "outgoing_total".into(),
                    "incoming_yes".into(),
                    "outgoing_values".into(),
                    "children_total".into(),
                    "children_yes".into(),
                    "nearest_value".into(),
                    "nearest_default".into(),
                    "nearest_derived".into(),
                    "nearest_virtual".into(),
                    "nearest_app".into(),
                ],
                cursor: None,
                page_size: 20,
                today: "2026-12-07".into(),
                note: None,
            },
        )
        .unwrap();
    let target = page
        .rows
        .iter()
        .find(|row| row.note == "Target.md")
        .unwrap();
    assert_eq!(
        target.formulas["incoming_total"].value,
        FormulaValue::Number(2.0)
    );
    assert_eq!(
        target.formulas["outgoing_total"].value,
        FormulaValue::Number(2.0)
    );
    assert_eq!(
        target.formulas["incoming_yes"].value,
        FormulaValue::Number(2.0)
    );
    assert_eq!(
        target.formulas["outgoing_values"].value,
        FormulaValue::Number(2.0)
    );
    assert_eq!(
        target.formulas["children_total"].value,
        FormulaValue::Number(2.0)
    );
    assert_eq!(
        target.formulas["children_yes"].value,
        FormulaValue::Number(2.0)
    );
    assert_eq!(target.formulas["nearest_value"].value, FormulaValue::Null);
    assert_eq!(
        target.formulas["nearest_value"].diagnostics[0].code,
        "nearest_conflict"
    );
    assert!(
        target.formulas["nearest_value"].diagnostics[0]
            .message
            .contains("Left.md")
    );
    assert!(
        target.formulas["nearest_value"].diagnostics[0]
            .message
            .contains("Right.md")
    );
    let child = page.rows.iter().find(|row| row.note == "Child.md").unwrap();
    assert_eq!(
        child.formulas["nearest_value"].value,
        FormulaValue::Text("target".into())
    );
    assert_eq!(
        child.formulas["nearest_default"].value,
        FormulaValue::Text("value_asserted".into())
    );
    assert_eq!(
        child.formulas["nearest_derived"].value,
        FormulaValue::Text("value_derived".into())
    );
    assert_eq!(
        child.formulas["nearest_virtual"].value,
        FormulaValue::List(vec![
            FormulaValue::Text("[[Child]]".into()),
            FormulaValue::Text("[[Leaf]]".into()),
        ])
    );
    assert_eq!(
        child.formulas["nearest_app"].value,
        FormulaValue::Text("value_app".into())
    );
    assert!(child.formulas["nearest_value"].diagnostics.is_empty());
}

#[test]
fn nearest_skips_conflicted_file_roots_and_ignores_block_values() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{
                "relation_a":{"type":"string","x-notes":{"kind":"link"}},
                "field_duplicate":{"type":"string"},
                "field_storage":{"type":"string","x-notes":{"storage":"app"}},
                "field_block":{"type":"string"},
                "nearest_duplicate":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_duplicate\")"}},
                "nearest_storage":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_storage\")"}},
                "nearest_block":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_block\")"}}
              }
            }"#,
        )
        .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"relation_a":{"transitive":true,"max_depth":3}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("owner.md"),
        "---\nrelation_a: \"[[entry]]\"\n---\n",
    )
    .unwrap();
    fs::write(
            dir.path().join("entry.md"),
            "---\nrelation_a: \"[[group]]\"\nfield_duplicate: Alpha\nfield_duplicate: Bravo\nfield_storage: Alpha\n---\n\n## Alpha\nfield_block:: Alpha\n\n## Bravo\nfield_block:: Bravo\n",
        )
        .unwrap();
    fs::write(
        dir.path().join("group.md"),
        "---\nfield_duplicate: item\n---\n",
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let catalog_state = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &catalog_state.path().join("device.json")).unwrap();
    for (path, value) in [("entry.md", "Alpha"), ("group.md", "Bravo")] {
        let note_id = catalog.ensure_note_identity(path).unwrap();
        catalog
            .set_app_property(&note_id, "field_storage", Value::String(value.into()), &[])
            .unwrap();
    }
    let (_index_dir, mut index) = index_for(&dir);
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let page = index
        .reader()
        .unwrap()
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec![
                    "nearest_duplicate".into(),
                    "nearest_storage".into(),
                    "nearest_block".into(),
                ],
                cursor: None,
                page_size: 10,
                today: "2026-12-08".into(),
                note: None,
            },
        )
        .unwrap();
    let owner = page.rows.iter().find(|row| row.note == "owner.md").unwrap();

    assert_eq!(
        owner.formulas["nearest_duplicate"].value,
        FormulaValue::Text("item".into())
    );
    assert!(
        owner.formulas["nearest_duplicate"]
            .diagnostics
            .iter()
            .any(|diagnostic| {
                diagnostic.code == "nearest_candidate_conflict"
                    && diagnostic.message.contains("entry.md")
            })
    );
    assert_eq!(
        owner.formulas["nearest_storage"].value,
        FormulaValue::Text("Bravo".into())
    );
    assert!(
        owner.formulas["nearest_storage"]
            .diagnostics
            .iter()
            .any(|diagnostic| {
                diagnostic.code == "nearest_candidate_conflict"
                    && diagnostic.message.contains("entry.md")
            })
    );
    assert_eq!(owner.formulas["nearest_block"].value, FormulaValue::Null);
    assert!(owner.formulas["nearest_block"].diagnostics.is_empty());
}

#[test]
fn nearest_cycle_through_formula_values_returns_null_with_a_cycle_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{
                "relation_a":{"type":"string","x-notes":{"kind":"link"}},
                "field_loop":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_loop\")"}}
              }
            }"#,
        )
        .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"relation_a":{"transitive":true,"max_depth":3}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nrelation_a: \"[[Bravo]]\"\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Bravo.md"),
        "---\nrelation_a: \"[[Alpha]]\"\n---\n",
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let page = index
        .reader()
        .unwrap()
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec!["field_loop".into()],
                cursor: None,
                page_size: 10,
                today: "2026-12-07".into(),
                note: None,
            },
        )
        .unwrap();
    let result = &page
        .rows
        .iter()
        .find(|row| row.note == "Alpha.md")
        .unwrap()
        .formulas["field_loop"];
    assert_eq!(result.value, FormulaValue::Null);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "cycle")
    );
}

#[test]
fn unavailable_formula_names_are_reported_once_and_evaluate_silently() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{
                "missing_relation_total":{"type":"number","x-notes":{"formula":"incoming_count(\"missing_relation\")"}},
                "missing_children_total":{"type":"number","x-notes":{"formula":"relational_child_count"}},
                "unknown_metric_value":{"type":"number","x-notes":{"formula":"missing_metric"}}
              }
            }"#,
        )
        .unwrap();
    fs::write(dir.path().join("Entry.md"), "A note.\n").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let page = reader
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec![
                    "missing_relation_total".into(),
                    "missing_children_total".into(),
                    "unknown_metric_value".into(),
                ],
                cursor: None,
                page_size: 10,
                today: "2026-12-07".into(),
                note: None,
            },
        )
        .unwrap();
    let row = &page.rows[0];
    for id in [
        "missing_relation_total",
        "missing_children_total",
        "unknown_metric_value",
    ] {
        assert_eq!(row.formulas[id].value, FormulaValue::Null);
        assert!(row.formulas[id].diagnostics.is_empty());
    }
    let diagnostics: Vec<(String, String, Option<String>)> = reader
        .conn
        .prepare(
            "SELECT code,message,key FROM diagnostics WHERE source_tag='metadata' ORDER BY code",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let schema_diagnostics = SchemaRegistry::load(dir.path()).unwrap().diagnostics;
    let unavailable = schema_diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "formula_unavailable_name")
        .collect::<Vec<_>>();
    assert_eq!(unavailable.len(), 3);
    assert!(
        unavailable
            .iter()
            .any(|diagnostic| diagnostic.key.as_deref() == Some("unknown_metric_value"))
    );
}

#[test]
fn diagnostic_count_excludes_formula_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/fixture.schema.json"),
        r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{
                "invalid_formula_value":{"type":"number","x-notes":{"formula":"1 + "}},
                "diagnostic_total":{"type":"number","x-notes":{"formula":"diagnostic_count"}}
              }
            }"#,
    )
    .unwrap();
    fs::write(dir.path().join("Entry.md"), "A note.\n").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let page = reader
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec!["diagnostic_total".into(), "invalid_formula_value".into()],
                cursor: None,
                page_size: 10,
                today: "2026-12-07".into(),
                note: None,
            },
        )
        .unwrap();
    let formulas = &page.rows[0].formulas;
    assert_eq!(
        formulas["diagnostic_total"].value,
        FormulaValue::Number(0.0)
    );
    assert_eq!(formulas["invalid_formula_value"].value, FormulaValue::Null);
    assert!(formulas["invalid_formula_value"].diagnostics.is_empty());
    let formula_diagnostics: i64 = reader
        .conn
        .query_row(
            "SELECT COUNT(*) FROM diagnostics WHERE code='invalid_formula'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(formula_diagnostics, 1);
}

#[test]
fn shape_conditions_exclude_shape_diagnostics_but_formula_counts_include_them() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}],"shapes":[
                {"requires_if":{"when":"diagnostic_count == 1","require":["field_owner"]}},
                {"requires_if":{"when":"property(\"field_derived\") == \"value_ready\"","require":["field_source"]}},
                {"exactly_one_of":["field_choice_a","field_choice_b"]}
              ]},
              "properties":{
                "field_status":{"type":"number"},
                "diagnostic_total":{"type":"number","x-notes":{"formula":"diagnostic_count"}}
              }
            }"#,
        )
        .unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/derive.toml"),
            "[[derive]]\nid = 'shape_count'\nwhen = 'diagnostic_count == 1'\nset = { field_derived = 'value_ready' }\n",
        )
        .unwrap();
    fs::write(
        dir.path().join("item.md"),
        "---\nfield_status: value_ready\n---\nA note.\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();

    let reader = index.reader().unwrap();
    let page = reader
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec!["diagnostic_total".into()],
                cursor: None,
                page_size: 10,
                today: "2026-12-07".into(),
                note: None,
            },
        )
        .unwrap();
    assert_eq!(
        page.rows[0].formulas["diagnostic_total"].value,
        FormulaValue::Number(4.0)
    );
    let shape_keys = reader
        .conn
        .prepare(
            "SELECT code,key FROM diagnostics
                 WHERE code LIKE 'shape_%' ORDER BY code,key",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(shape_keys.iter().any(|(code, key)| {
        code == "shape_requires_if" && key.as_deref() == Some("field_owner")
    }));
    assert!(shape_keys.iter().any(|(code, key)| {
        code == "shape_requires_if" && key.as_deref() == Some("field_source")
    }));
    assert!(
        shape_keys
            .iter()
            .any(|(code, _)| code == "shape_exactly_one_of")
    );
}

#[test]
fn requires_if_shapes_read_relation_collections_and_nearest() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}],"shapes":[
                {"requires_if":{"when":"incoming_count(\"group\") > 0","require":["owner"]}},
                {"requires_if":{"when":"count(incoming(\"group\") where property(\"status\") == \"ready\") > 0","require":["source"]}},
                {"requires_if":{"when":"nearest(\"group\", \"status\") == \"ready\"","require":["entry"]}}
              ]},
              "properties":{
                "group":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}},
                "status":{"type":"string"},
                "owner":{"type":"string"},
                "source":{"type":"string"},
                "entry":{"type":"string"}
              }
            }"#,
        )
        .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"group":{"transitive":true,"max_depth":4}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nstatus: ready\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Bravo.md"),
        "---\ngroup: \"[[Alpha]]\"\nstatus: ready\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("item.md"),
        "---\ngroup: \"[[Bravo]]\"\n---\nEntry.\n",
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let diagnostics = reader
        .conn
        .prepare(
            "SELECT f.path,d.key FROM diagnostics d
                 JOIN files f ON f.file_id=d.file_id
                 WHERE d.code='shape_requires_if' ORDER BY f.path,d.key",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        diagnostics,
        [
            ("Alpha.md".into(), "owner".into()),
            ("Alpha.md".into(), "source".into()),
            ("Bravo.md".into(), "entry".into()),
            ("Bravo.md".into(), "owner".into()),
            ("item.md".into(), "entry".into()),
        ]
    );
}

#[test]
fn promoted_links_respect_heading_scopes_and_skip_embeds_and_code() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{
              "represents":{"inverse":"represented_by","cardinality":"one","promote":[{"heading":"Relevant"}]},
              "scoped":{"inverse":"scoped_by","promote":[{"where":"property(\"role\") == \"definition\""}]}
            }"#,
        )
        .unwrap();
    fs::write(
            dir.path().join("A.md"),
            "## Relevant\nrole:: definition\n\nThis prose points to [[B]] and [[C]].\n\n### Nested\n\nA nested link to [[B]] also matches.\n\nAn unresolved target [[Missing]] stays visible as a diagnostic.\n\n![[D]]\n\n```md\n[[D]]\n```\n\n## Other\n\n[[D]] is outside the selected heading.\n",
        )
        .unwrap();
    for name in ["B", "C", "D"] {
        fs::write(dir.path().join(format!("{name}.md")), "Target.\n").unwrap();
    }

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let page = index
        .reader()
        .unwrap()
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 10,
                today: "2026-12-07".into(),
                note: None,
            },
        )
        .unwrap();
    let a = page.rows.iter().find(|row| row.note == "A.md").unwrap();
    let represents = a
        .properties
        .iter()
        .find(|property| property.key == "represents")
        .unwrap();
    assert_eq!(represents.origin, PropertyOrigin::Virtual);
    assert_eq!(
        represents.value,
        Some(serde_json::json!(["[[B]]", "[[C]]"]))
    );
    assert!(represents.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "relation_cardinality" && diagnostic.span.is_some()
    }));
    assert!(represents.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "relation_unresolved" && diagnostic.span.is_some()
    }));
    let b = page.rows.iter().find(|row| row.note == "B.md").unwrap();
    assert!(b.properties.iter().any(|property| {
        property.key == "represented_by"
            && property.origin == PropertyOrigin::Virtual
            && property.value == Some(serde_json::json!(["[[A]]"]))
    }));
    assert!(b.properties.iter().any(|property| {
        property.key == "scoped_by"
            && property.origin == PropertyOrigin::Virtual
            && property.value == Some(serde_json::json!(["[[A]]"]))
    }));
    let c = page.rows.iter().find(|row| row.note == "C.md").unwrap();
    assert!(c.properties.iter().any(|property| {
        property.key == "represented_by"
            && property.origin == PropertyOrigin::Virtual
            && property.value == Some(serde_json::json!(["[[A]]"]))
    }));
    let d = page.rows.iter().find(|row| row.note == "D.md").unwrap();
    assert!(
        !d.properties
            .iter()
            .any(|property| property.key == "represented_by")
    );
}

#[test]
fn a_promotion_scope_uses_a_default_only_where_nothing_is_written() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "Status":{"type":"string","default":"open"}}}"#,
        ),
        (
            ".notes-app/predicates.json",
            r#"{"scoped":{"promote":[{"where":"property(\"Status\") == \"open\""}]}}"#,
        ),
        ("Target.md", "Target.\n"),
        ("Alpha.md", "Nothing is written, [[Target]].\n"),
        (
            "Bravo.md",
            "In another letter case [status:: done], [[Target]].\n",
        ),
        (
            "Charlie.md",
            "Two values [Status:: done] [Status:: later], [[Target]].\n",
        ),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let sources = index
        .conn
        .prepare("SELECT source_path FROM cached_promoted_edges ORDER BY source_path")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(sources, ["Alpha.md"]);
    assert_promoted_edges_cache_matches_oracle(&index, &vault);
}

#[test]
fn block_referrers_include_percent_encoded_markdown_fragments() {
    let dir = sample();
    fs::write(dir.path().join("Source.md"), "Source block ^block-a\n").unwrap();
    fs::write(
        dir.path().join("Other.md"),
        "[See the block](Source.md%23%5Eblock-a)\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();

    let referrers = index
        .reader()
        .unwrap()
        .block_referrers(&vault, "Source.md", "block-a")
        .unwrap();
    assert_eq!(
        referrers
            .into_iter()
            .map(|referrer| referrer.note)
            .collect::<Vec<_>>(),
        ["Other.md"]
    );
}

#[test]
fn fragments_resolve_by_anchor_and_heading() {
    let dir = sample();
    fs::write(
        dir.path().join("Doc.md"),
        "# Intro\n\ntext ^first\n\n## Section\n\nmore ^FIRST\n",
    )
    .unwrap();
    let (_d, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(
        idx.reader()
            .unwrap()
            .fragment_line("Doc.md", "^first")
            .unwrap(),
        Some(3),
        "first of the duplicates"
    );
    assert_eq!(
        idx.reader()
            .unwrap()
            .fragment_line("Doc.md", "Section")
            .unwrap(),
        Some(5)
    );
    assert_eq!(
        idx.reader()
            .unwrap()
            .fragment_line("Doc.md", "Intro#Section")
            .unwrap(),
        Some(5)
    );
    assert_eq!(
        idx.reader()
            .unwrap()
            .fragment_line("Doc.md", "^missing")
            .unwrap(),
        None
    );
    let d = idx.reader().unwrap().diagnostics().unwrap();
    assert!(
        d.iter()
            .any(|d| d.path == "Doc.md" && d.kind == DiagnosticKind::DuplicateBlockId)
    );
}

#[test]
fn frontmatter_is_stored_as_raw_and_tree() {
    let dir = sample();
    fs::write(
        dir.path().join("Meta.md"),
        "---\ntags: [a, b]\nnested:\n  k: 1\n---\nx\n",
    )
    .unwrap();
    let (_d, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let (raw, value) = idx
        .reader()
        .unwrap()
        .frontmatter("Meta.md")
        .unwrap()
        .unwrap();
    assert_eq!(raw, "tags: [a, b]\nnested:\n  k: 1");
    assert_eq!(
        value.unwrap(),
        serde_json::json!({"tags": ["a", "b"], "nested": {"k": 1}})
    );
}

#[test]
fn a_damaged_index_is_rebuilt() {
    let idx_dir = tempfile::tempdir().unwrap();
    let path = idx_dir.path().join("v.sqlite");
    fs::write(&path, b"this is not a database").unwrap();
    let (_idx, rebuilt) = Index::open(&path).unwrap();
    assert!(rebuilt.is_some());
}

#[test]
fn a_rebuild_swaps_a_finished_file_in_and_clears_stale_sidecars() {
    let idx_dir = tempfile::tempdir().unwrap();
    let path = idx_dir.path().join("v.sqlite");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE old_shape(x); PRAGMA user_version={};",
            SCHEMA_VERSION - 1
        ))
        .unwrap();
    }
    let wal = idx_dir.path().join("v.sqlite-wal");
    let shm = idx_dir.path().join("v.sqlite-shm");
    fs::write(&wal, b"stale write-ahead log").unwrap();
    fs::write(&shm, b"stale shared memory").unwrap();

    let (index, rebuilt) = Index::open(&path).unwrap();
    assert!(rebuilt.is_some());
    let tables: i64 = index
        .conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='old_shape'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tables, 0);
    assert!(
        !idx_dir.path().join("v.sqlite.rebuild").exists(),
        "the temporary file must not outlive the swap"
    );
    assert_ne!(fs::read(&wal).unwrap_or_default(), b"stale write-ahead log");
}

#[cfg(unix)]
#[test]
fn paths_that_differ_only_by_case_index_cleanly_and_share_a_fold() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Notes.md"), "A\n").unwrap();
    fs::write(dir.path().join("notes.md"), "B\n").unwrap();
    // A case-insensitive volume cannot hold both files.
    if fs::read_dir(dir.path()).unwrap().count() < 2 {
        return;
    }
    let (_idx_dir, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let folds: Vec<(String, String)> = idx
        .conn
        .prepare("SELECT path, path_fold FROM files ORDER BY path")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        folds,
        [
            ("Notes.md".to_string(), "notes.md".to_string()),
            ("notes.md".to_string(), "notes.md".to_string()),
        ]
    );
}

fn indexed(files: &[(&str, &str)]) -> (tempfile::TempDir, tempfile::TempDir, Index) {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let p = dir.path().join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    let (idx_dir, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    (dir, idx_dir, idx)
}

#[test]
fn rule_property_vocabulary_uses_schema_index_derivation_and_allowed_interop_keys() {
    let (dir, _index_dir, index) = indexed(&[
        (
            ".notes-app/schemas/item.schema.json",
            r#"{
                  "$id":"item",
                  "x-notes":{"match":[{"folder":"**"}]},
                  "type":"object",
                  "properties":{
                    "status":{"type":"string","x-notes":{"formula":"\"Alpha\""}}
                  }
                }"#,
        ),
        (
            ".notes-app/rules/10-derived.toml",
            "[[derive]]\nid='item-rule'\nwhen='property(\"group\") == \"Alpha\"'\nset={ owner='Bravo' }\n",
        ),
        (
            "item.md",
            "---\ngroup: Alpha\nstatus: Alpha\nentry: \"!unset\"\n---\nitem\n",
        ),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let derivations = crate::derivations::DerivationRegistry::load(dir.path());
    let known = index
        .reader()
        .unwrap()
        .known_rule_properties(&vault, &derivations)
        .unwrap()
        .unwrap();

    for key in ["status", "group", "owner", "tags", "aliases"] {
        assert!(known.contains(key), "missing known key {key}: {known:?}");
    }
    for key in ["type", "cssclasses", "title", "id"] {
        assert!(
            !known.contains(key),
            "built-in property key {key} is not part of the interop vocabulary"
        );
    }
    assert!(
        !known.contains("entry"),
        "a key occurring only as !unset is not known: {known:?}"
    );
}

fn assert_query_caches_match_oracles(index: &Index) {
    const CHECKS: [(&str, &str); 5] = [
            (
                "block ancestry",
                "SELECT EXISTS(SELECT block_id,ancestor_id,depth FROM block_ancestry
                                EXCEPT SELECT block_id,ancestor_id,depth FROM cache_block_ancestry)
                    OR EXISTS(SELECT block_id,ancestor_id,depth FROM cache_block_ancestry
                                EXCEPT SELECT block_id,ancestor_id,depth FROM block_ancestry)",
            ),
            (
                "effective properties",
                "SELECT EXISTS(SELECT scope_id,key,value_type,value_text,value_num,value_json,
                                      source_scope_id,origin,depth,has_conflict,limit_exceeded
                                 FROM effective_properties
                                EXCEPT
                               SELECT scope_id,key,value_type,value_text,value_num,value_json,
                                      source_scope_id,origin,depth,has_conflict,limit_exceeded
                                 FROM cache_effective_properties)
                    OR EXISTS(SELECT scope_id,key,value_type,value_text,value_num,value_json,
                                      source_scope_id,origin,depth,has_conflict,limit_exceeded
                                 FROM cache_effective_properties
                                EXCEPT
                               SELECT scope_id,key,value_type,value_text,value_num,value_json,
                                      source_scope_id,origin,depth,has_conflict,limit_exceeded
                                 FROM effective_properties)",
            ),
            (
                "relation edges",
                "SELECT EXISTS(SELECT predicate,origin_key,source_path,target_path,target_text,
                                      origin,block_id,byte_start,byte_end FROM relation_edges_expanded
                                EXCEPT SELECT predicate,origin_key,source_path,target_path,target_text,
                                      origin,block_id,byte_start,byte_end FROM cached_relation_edges)
                    OR EXISTS(SELECT predicate,origin_key,source_path,target_path,target_text,
                                      origin,block_id,byte_start,byte_end FROM cached_relation_edges
                                EXCEPT SELECT predicate,origin_key,source_path,target_path,target_text,
                                      origin,block_id,byte_start,byte_end FROM relation_edges_expanded)",
            ),
            (
                "promoted edges",
                "SELECT EXISTS(SELECT predicate,origin_key,source_path,target_path,target_text,
                                      origin,block_id,byte_start,byte_end FROM promoted_edges
                                EXCEPT SELECT predicate,origin_key,source_path,target_path,target_text,
                                      origin,block_id,byte_start,byte_end FROM cached_promoted_edges)
                    OR EXISTS(SELECT predicate,origin_key,source_path,target_path,target_text,
                                      origin,block_id,byte_start,byte_end FROM cached_promoted_edges
                                EXCEPT SELECT predicate,origin_key,source_path,target_path,target_text,
                                      origin,block_id,byte_start,byte_end FROM promoted_edges)",
            ),
            (
                "relation closure",
                "SELECT EXISTS(SELECT predicate,source_path,target_path,depth FROM relation_closure
                                EXCEPT SELECT predicate,source_path,target_path,depth
                                          FROM cached_relation_closure)
                    OR EXISTS(SELECT predicate,source_path,target_path,depth FROM cached_relation_closure
                                EXCEPT SELECT predicate,source_path,target_path,depth
                                          FROM relation_closure)",
            ),
        ];
    let mismatches = CHECKS
        .iter()
        .filter_map(|(name, query)| {
            index
                .conn
                .query_row(query, [], |row| row.get::<_, bool>(0))
                .unwrap()
                .then_some(*name)
        })
        .collect::<Vec<_>>();
    assert!(
        mismatches.is_empty(),
        "query caches differ from Appendix A views: {mismatches:?}"
    );
}

fn oracle_relation_closure(index: &Index) -> BTreeSet<(String, String, String, i64)> {
    let max_depths = {
        let mut stmt = index
            .conn
            .prepare("SELECT name,max_depth FROM predicate_rules")
            .unwrap();
        stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
        })
        .unwrap()
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        .unwrap()
    };
    let edges = {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT predicate,source_path,target_path FROM relation_edges_expanded
                      WHERE target_path IS NOT NULL",
            )
            .unwrap();
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
    };

    let mut outgoing = BTreeMap::<(String, String), BTreeSet<String>>::new();
    let mut predicates = BTreeSet::new();
    let mut sources = BTreeSet::new();
    for (predicate, source, target) in edges {
        predicates.insert(predicate.clone());
        sources.insert((predicate.clone(), source.clone()));
        outgoing
            .entry((predicate, source))
            .or_default()
            .insert(target);
    }

    let mut expected = BTreeSet::new();
    for predicate in predicates {
        let max_depth = max_depths.get(&predicate).copied().unwrap_or(1);
        for (_, source) in sources.iter().filter(|(name, _)| name == &predicate) {
            let mut depths = HashMap::from([(source.clone(), 0usize)]);
            let mut queue = VecDeque::from([source.clone()]);
            while let Some(path) = queue.pop_front() {
                let depth = depths[&path];
                if depth >= max_depth {
                    continue;
                }
                if let Some(targets) = outgoing.get(&(predicate.clone(), path)) {
                    for target in targets {
                        let next_depth = depth + 1;
                        if target == source
                            || depths
                                .get(target)
                                .is_some_and(|seen_depth| *seen_depth <= next_depth)
                        {
                            continue;
                        }
                        depths.insert(target.clone(), next_depth);
                        queue.push_back(target.clone());
                    }
                }
            }
            expected.extend(depths.into_iter().filter_map(|(target, depth)| {
                (target.as_str() != source.as_str())
                    .then(|| (predicate.clone(), source.clone(), target, depth as i64))
            }));
        }
    }
    expected
}

fn assert_relation_closure_cache_matches_oracle(index: &Index) {
    let actual = {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT predicate,source_path,target_path,depth
                       FROM cached_relation_closure",
            )
            .unwrap();
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<BTreeSet<_>>>()
        .unwrap()
    };
    assert_eq!(
        actual,
        oracle_relation_closure(index),
        "relation closure cache differs from bounded Rust walk"
    );
}

/// One promoted edge as the oracle reports it.
type PromotedEdge = (
    String,
    String,
    String,
    Option<String>,
    String,
    String,
    Option<String>,
    u32,
    u32,
);

fn oracle_promoted_edges(index: &Index, vault: &Vault) -> BTreeSet<PromotedEdge> {
    let predicates = crate::predicates::PredicateRegistry::load(vault.root()).unwrap();
    let links = {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT f.path,f.file_id,l.target_raw,l.source_block_id,l.byte_start,l.byte_end,
                            (SELECT h.heading_path FROM block_ancestry a
                               JOIN blocks h ON h.block_id=a.ancestor_id
                              WHERE a.block_id=l.source_block_id AND h.kind='heading'
                                AND h.heading_path IS NOT NULL
                              ORDER BY a.depth LIMIT 1)
                       FROM links l JOIN files f ON f.file_id=l.source_file_id
                      WHERE l.wiki=1 AND l.kind='wikilink' AND l.source_block_id IS NOT NULL
                        AND l.byte_start IS NOT NULL AND l.byte_end IS NOT NULL
                      ORDER BY f.path,l.link_id",
            )
            .unwrap();
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, u32>(4)?,
                row.get::<_, u32>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
    };

    let today = local_today();
    let mut expected = BTreeSet::new();
    for (source, file_id, target_text, block_id, start, end, heading_path) in links {
        let mut properties = BTreeMap::new();
        // A default fills in only for a key that nothing is written for, conflicted or not.
        let mut written = BTreeSet::new();
        {
            let mut stmt = index
                .conn
                .prepare(
                    "SELECT key,value_type,value_text,value_num,value_json,has_conflict
                           FROM effective_properties WHERE scope_id=?1",
                )
                .unwrap();
            let rows = stmt
                .query_map([&block_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<f64>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, bool>(5)?,
                    ))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            for (key, value_type, text, number, json, conflicted) in rows {
                written.insert(key.to_lowercase());
                if !conflicted {
                    let value = property_value(&value_type, text, number, json);
                    properties.insert(key, FormulaValue::from_json(&value));
                }
            }
        }
        {
            let mut stmt = index
                .conn
                .prepare(
                    "SELECT key,default_json FROM field_rules
                          WHERE file_id=?1 AND default_json IS NOT NULL",
                )
                .unwrap();
            let defaults = stmt
                .query_map([&file_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            for (key, json) in defaults {
                if !written.contains(&key.to_lowercase())
                    && let Ok(value) = serde_json::from_str::<Value>(&json)
                {
                    properties.insert(key, FormulaValue::from_json(&value));
                }
            }
        }

        let headings = heading_path
            .as_deref()
            .into_iter()
            .flat_map(|path| path.split('#'))
            .collect::<Vec<_>>();
        for (predicate, definition) in &predicates.definitions {
            let selected = definition.promote.iter().any(|selector| match selector {
                crate::predicates::PromotionSelector::Heading { heading } => headings
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(heading)),
                crate::predicates::PromotionSelector::Where { expression } => {
                    let mut engine = FormulaEngine::default();
                    engine.insert("promotion_scope", expression).is_ok()
                        && engine
                            .evaluate(
                                "promotion_scope",
                                &FormulaData {
                                    entity_id: block_id.clone(),
                                    properties: properties.clone(),
                                    today: today.clone(),
                                    ..FormulaData::default()
                                },
                            )
                            .is_ok_and(|result| result.value == FormulaValue::Bool(true))
                }
            });
            if !selected {
                continue;
            }
            let target_path = vault
                .resolve_link(&link_name(&target_text, LinkKind::Wikilink))
                .filter(|entry| entry.kind == EntryKind::Note)
                .map(|entry| entry.path.clone());
            expected.insert((
                predicate.clone(),
                predicate.clone(),
                source.clone(),
                target_path,
                target_text.clone(),
                "promoted".to_string(),
                Some(block_id.clone()),
                start,
                end,
            ));
        }
    }
    expected
}

fn assert_promoted_edges_cache_matches_oracle(index: &Index, vault: &Vault) {
    let actual = {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT predicate,origin_key,source_path,target_path,target_text,origin,
                            block_id,byte_start,byte_end
                       FROM cached_promoted_edges",
            )
            .unwrap();
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, u32>(7)?,
                row.get::<_, u32>(8)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<BTreeSet<_>>>()
        .unwrap()
    };
    let expected = oracle_promoted_edges(index, vault);
    assert_eq!(
        actual, expected,
        "promoted edges cache differs from Rust selector evaluation"
    );
}

fn seeded_pick(seed: &mut u64, len: usize) -> usize {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*seed >> 33) as usize % len
}

fn randomized_note(note: usize, revision: usize, seed: &mut u64) -> String {
    let values = ["Alpha", "Bravo", "café", "😀 entry"];
    let targets = ["Alpha", "Bravo", "Charlie", "Delta", "Missing"];
    let value = values[seeded_pick(seed, values.len())];
    let target = targets[seeded_pick(seed, targets.len())];
    let body_target = targets[seeded_pick(seed, targets.len())];
    let promoted_target = ["Bravo", "Charlie", "Delta", "Alpha"][note];
    let promoted_only_link = if note == 0 { " [[Echo]]" } else { "" };
    let chain_target = ["Bravo", "Charlie", "Delta", "Missing"][note];
    let has_child = seeded_pick(seed, 2) == 0 || note == 3;
    let mut lines = vec![
        "---".to_string(),
        format!("status: '{value}'"),
        format!("edge: \"[[{target}]]\""),
        format!("represents: \"[[{promoted_target}]]\""),
        format!("similar: \"[[{body_target}]]\""),
        format!("chain: \"[[{chain_target}]]\""),
        "---".to_string(),
        String::new(),
        "# Group".to_string(),
        String::new(),
        format!("status:: {value}"),
        format!(
            "item{note} revision{revision} Alpha é😀 [[{body_target}]] [[{promoted_target}]] [[{promoted_target}]]{promoted_only_link}"
        ),
    ];
    if has_child {
        lines.extend([
            String::new(),
            "## Entry".to_string(),
            String::new(),
            format!("owner:: {}", if note == 3 { "Alpha" } else { value }),
            format!("entry revision{revision} Bravo [[{target}]]"),
        ]);
    }

    let mut source = String::new();
    if note == 1 {
        source.push('\u{feff}');
    }
    for (line, text) in lines.iter().enumerate() {
        source.push_str(text);
        let newline = match note {
            0 => "\n",
            1 => "\r\n",
            _ if (line + revision).is_multiple_of(2) => "\r\n",
            _ => "\n",
        };
        source.push_str(newline);
    }
    source
}

fn apply_seeded_text_edits(source: &mut String, seed: &mut u64) -> u8 {
    const FRAGMENTS: [&str; 9] = [
        "é😀",
        " [[Alpha]]",
        "\n",
        "\r\n",
        "\r",
        "\n## Entry\n\nowner:: Alpha\nentry [[Bravo]]\n",
        "\r\n## Topic\r\n\r\nstatus:: café\r\n[[Charlie]]",
        "\nitem:: 😀\n",
        " [[Delta]]",
    ];
    let edit_count = 1 + seeded_pick(seed, 5);
    let mut kinds = 0u8;

    for _ in 0..edit_count {
        // Treat the BOM as file metadata, not an editable character in the document.
        let bom_len = if source.starts_with('\u{feff}') { 3 } else { 0 };
        let mut boundaries = source
            .char_indices()
            .map(|(offset, _)| offset)
            .filter(|offset| *offset >= bom_len)
            .collect::<Vec<_>>();
        boundaries.push(source.len());

        let start_index = seeded_pick(seed, boundaries.len());
        let start = boundaries[start_index];
        let can_replace = start_index + 1 < boundaries.len();
        let kind = if can_replace { seeded_pick(seed, 3) } else { 0 };
        kinds |= 1 << kind;

        if kind == 0 {
            let fragment = FRAGMENTS[seeded_pick(seed, FRAGMENTS.len())];
            source.insert_str(start, fragment);
            continue;
        }

        let remaining = boundaries.len() - 1 - start_index;
        let span_len = 1 + seeded_pick(seed, remaining.min(8));
        let end = boundaries[start_index + span_len];
        if kind == 1 {
            source.replace_range(start..end, "");
        } else {
            let fragment = FRAGMENTS[seeded_pick(seed, FRAGMENTS.len())];
            source.replace_range(start..end, fragment);
        }
    }

    kinds
}

fn cache_parity_rows(index: &Index) -> Vec<String> {
    let mut stmt = index
            .conn
            .prepare(
                "SELECT json_array('ancestry',f.path,b.ordinal,a.ordinal,c.depth)
                   FROM cache_block_ancestry c
                   JOIN blocks b ON b.block_id=c.block_id
                   JOIN blocks a ON a.block_id=c.ancestor_id
                   JOIN files f ON f.file_id=b.file_id
                 UNION ALL
                 SELECT json_array('property',f.path,t.ordinal,c.key,c.value_type,c.value_text,
                                   c.value_num,c.value_json,s.ordinal,c.origin,c.depth,
                                   c.has_conflict)
                   FROM cache_effective_properties c
                   JOIN blocks t ON t.block_id=c.scope_id
                   JOIN files f ON f.file_id=t.file_id
                   LEFT JOIN blocks s ON s.block_id=c.source_scope_id
                 UNION ALL
                 SELECT json_array('edge',e.predicate,e.origin_key,e.source_path,e.target_path,
                                   e.target_text,e.origin,owner.path,b.ordinal,e.byte_start,e.byte_end)
                   FROM cached_relation_edges e
                   LEFT JOIN blocks b ON b.block_id=e.block_id
                   LEFT JOIN files owner ON owner.file_id=b.file_id
                 UNION ALL
                 SELECT json_array('promoted',e.predicate,e.origin_key,e.source_path,e.target_path,
                                   e.target_text,e.origin,owner.path,b.ordinal,e.byte_start,e.byte_end)
                   FROM cached_promoted_edges e
                   LEFT JOIN blocks b ON b.block_id=e.block_id
                   LEFT JOIN files owner ON owner.file_id=b.file_id
                 UNION ALL
                 SELECT json_array('closure',predicate,source_path,target_path,depth)
                   FROM cached_relation_closure
                 ORDER BY 1",
            )
            .unwrap();
    stmt.query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn property_value(
    value_type: &str,
    text: Option<String>,
    number: Option<f64>,
    json: Option<String>,
) -> Value {
    match PropertyType::parse(value_type).unwrap() {
        PropertyType::Number => number.map(Value::from),
        PropertyType::Boolean => text
            .as_deref()
            .and_then(|value| value.parse::<bool>().ok())
            .map(Value::Bool),
        PropertyType::List | PropertyType::Link | PropertyType::Enum => json
            .as_deref()
            .and_then(|value| serde_json::from_str(value).ok())
            .or_else(|| text.map(Value::String)),
        _ => text.map(Value::String),
    }
    .unwrap_or(Value::Null)
}

fn assert_file_effective_properties_match_view(index: &Index) {
    // Map this schema's null block scope onto the Appendix A effective-property view shape.
    index
        .conn
        .execute_batch(
            "CREATE TEMP VIEW IF NOT EXISTS parity_effective_properties AS
                 SELECT p.file_id,
                        p.scope_id,
                        p.key,p.value_text,p.value_num,p.value_type,p.origin,p.value_json,
                        CASE WHEN p.conflict=0 THEN 'valid' ELSE 'conflict' END AS status
                   FROM main.properties p;
                 CREATE TEMP VIEW IF NOT EXISTS file_effective_properties AS
                 SELECT file_id,key,value_text,value_num,value_type,origin,status,value_json
                   FROM parity_effective_properties
                  WHERE scope_id=file_id AND status='valid';",
        )
        .unwrap();

    let reader = index.reader().unwrap();
    let files = {
        let mut stmt = reader
            .conn
            .prepare("SELECT file_id,path FROM files ORDER BY path")
            .unwrap();
        stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
    };
    let mut actual = Vec::new();
    for (file_id, path) in files {
        for property in reader.note_metadata(&file_id).unwrap().properties {
            if property.conflicted {
                continue;
            }
            actual.push(
                serde_json::json!([
                    &path,
                    property.key,
                    serde_json::to_value(property.value_type).unwrap(),
                    property.value,
                    serde_json::to_value(property.origin).unwrap(),
                ])
                .to_string(),
            );
        }
    }
    drop(reader);

    let mut stmt = index
        .conn
        .prepare(
            "SELECT f.path,p.key,p.value_type,p.value_text,p.value_num,p.value_json,p.origin
                   FROM file_effective_properties p JOIN files f ON f.file_id=p.file_id
                  WHERE p.status='valid'
                  ORDER BY f.path,p.key",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
            ))
        })
        .unwrap();
    let mut expected = rows
        .map(|row| {
            let (path, key, value_type, text, number, json, origin) = row.unwrap();
            serde_json::json!([
                path,
                key,
                serde_json::to_value(PropertyType::parse(&value_type).unwrap()).unwrap(),
                property_value(&value_type, text, number, json),
                origin,
            ])
            .to_string()
        })
        .collect::<Vec<_>>();
    actual.sort();
    expected.sort();
    assert_eq!(actual, expected, "file_effective_properties view parity");
}

/// What search also reads of a note: its tags, front matter values and link targets.
fn text_outside_the_body(analysis: &crate::markdown::Analysis) -> String {
    fn leaves(value: &Value, into: &mut String) {
        match value {
            Value::Array(items) => items.iter().for_each(|item| leaves(item, into)),
            Value::Object(map) => map.values().for_each(|item| leaves(item, into)),
            Value::String(text) => into.push_str(&format!(" {text}")),
            Value::Number(number) => into.push_str(&format!(" {number}")),
            _ => {}
        }
    }
    let mut out = String::new();
    if let Some(value) = analysis.frontmatter.as_ref().and_then(|f| f.value.as_ref()) {
        leaves(value, &mut out);
    }
    for tag in &analysis.tags {
        out.push_str(&format!(" {}", tag.name));
    }
    for link in &analysis.links {
        out.push_str(&format!(" {}", link.target));
    }
    out
}

fn assert_search_matches_oracle(index: &Index, vault: &Vault) {
    const QUERIES: &[&str] = &[
        "alpha",
        "alp",
        "bravo",
        "café",
        "cafe",
        "charlie",
        "delta",
        "missing",
        "echo",
        "entry",
        "entry revision",
        "item",
        "item0",
        "item3",
        "status",
        "owner",
        "revision",
        "revi",
        "group",
        "represents",
        "similar",
        "chain",
        "edge",
        "notfound",
    ];
    let oracle = Connection::open_in_memory().unwrap();
    oracle
        .execute_batch(
            "CREATE TABLE notes(note_id INTEGER PRIMARY KEY,path TEXT NOT NULL);
                 CREATE VIRTUAL TABLE note_fts USING fts5(
                   title,body,outside,tokenize='unicode61 remove_diacritics 2'
                 );",
        )
        .unwrap();
    let paths = {
        let mut stmt = index
            .conn
            .prepare("SELECT path FROM files ORDER BY path")
            .unwrap();
        stmt.query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    for (offset, path) in paths.iter().enumerate() {
        let source = fs::read_to_string(vault.root().join(path)).unwrap();
        let analysis = analyze(&source);
        let filename = Path::new(path).file_name().unwrap().to_str().unwrap();
        let title = filename
            .strip_suffix(".md")
            .or_else(|| filename.strip_suffix(".MD"))
            .unwrap_or(filename);
        let note_id = offset as i64 + 1;
        oracle
            .execute(
                "INSERT INTO notes(note_id,path) VALUES(?1,?2)",
                params![note_id, path],
            )
            .unwrap();
        oracle
            .execute(
                "INSERT INTO note_fts(rowid,title,body,outside) VALUES(?1,?2,?3,?4)",
                params![
                    note_id,
                    title,
                    analysis.text,
                    text_outside_the_body(&analysis)
                ],
            )
            .unwrap();
    }

    let reader = index.reader().unwrap();
    for query in QUERIES {
        let query_terms = fts_query(query).unwrap();
        let mut expected = oracle
            .prepare(
                "SELECT n.path FROM note_fts JOIN notes n ON n.note_id=note_fts.rowid
                      WHERE note_fts MATCH ?1 ORDER BY bm25(note_fts,10.0,1.0,1.0) LIMIT 100",
            )
            .unwrap()
            .query_map([query_terms], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        let mut actual = reader.search(query, 100).unwrap();
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected, "FTS oracle parity for {query:?}");
    }
}

fn assert_note_link_metrics_match_view(index: &Index, vault: &Vault) {
    // The view counts the stored link targets; the query below resolves links when it reads.
    let expected = {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT f.path,m.backlink_count,m.in_degree_distinct
                       FROM note_link_metrics m JOIN files f ON f.file_id=m.file_id",
            )
            .unwrap();
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .unwrap()
        .map(|row| row.map(|(path, backlinks, degree)| (path, (backlinks, degree))))
        .collect::<rusqlite::Result<HashMap<_, _>>>()
        .unwrap()
    };
    let reader = index.reader().unwrap();
    let page = reader
        .query(
            vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec!["degree".into(), "backlinks".into()],
                cursor: None,
                page_size: 100,
                today: "2026-12-13".into(),
                note: None,
            },
        )
        .unwrap();
    for row in page.rows {
        let (backlink_count, degree) = expected
            .get(&row.note)
            .copied()
            .unwrap_or_else(|| panic!("missing note_link_metrics row for {}", row.note));
        assert_eq!(
            row.formulas["degree"].value,
            FormulaValue::Number(degree as f64),
            "in_degree_distinct oracle for {}",
            row.note
        );
        assert_eq!(
            row.formulas["backlinks"].value,
            FormulaValue::Number(backlink_count as f64),
            "backlink_count oracle for {}",
            row.note
        );
    }
}

fn assert_promoted_only_target_degree(index: &Index, vault: &Vault) {
    let has_promoted_without_authored: bool = index
        .conn
        .query_row(
            "SELECT EXISTS(
                   SELECT 1 FROM relation_edge_facets
                    WHERE predicate='represents'
                      AND source_path='Alpha.md'
                      AND target_path='Echo.md'
                      AND origin='promoted'
                 ) AND NOT EXISTS(
                   SELECT 1 FROM relation_edge_facets
                    WHERE predicate='represents'
                      AND source_path='Alpha.md'
                      AND target_path='Echo.md'
                      AND origin='authored'
                 )",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        has_promoted_without_authored,
        "fixture must include a promoted represents edge without an authored twin"
    );

    let page = index
        .reader()
        .unwrap()
        .query(
            vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec!["degree".into()],
                cursor: None,
                page_size: 100,
                today: "2026-12-13".into(),
                note: None,
            },
        )
        .unwrap();
    let echo = page
        .rows
        .iter()
        .find(|row| row.note == "Echo.md")
        .expect("promoted-only target should be in the note query");
    assert_eq!(
        echo.formulas["degree"].value,
        FormulaValue::Number(1.0),
        "in_degree_distinct includes the promoted-only represents edge"
    );
}

fn assert_chain_depth_is_bounded(index: &Index) {
    let beyond_limit: bool = index
        .conn
        .query_row(
            "SELECT EXISTS(
                   SELECT 1 FROM cached_relation_closure
                    WHERE predicate='chain'
                      AND source_path='Alpha.md'
                      AND target_path='Delta.md'
                 )",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!beyond_limit, "relation closure exceeded max_depth");
}

fn assert_chain_fixture_reaches_limit(index: &Index) {
    let at_limit: bool = index
        .conn
        .query_row(
            "SELECT EXISTS(
                   SELECT 1 FROM cached_relation_closure
                    WHERE predicate='chain'
                      AND source_path='Alpha.md'
                      AND target_path='Charlie.md'
                      AND depth=2
                 )",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(at_limit, "fixture did not reach the declared max_depth");
}

#[test]
fn relation_oracles_cover_cycles_depth_limits_and_unresolved_targets() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{"edge":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}}}
            }"#,
        )
        .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{
              "edge":{"transitive":true,"max_depth":2},
              "promoted":{"promote":[{"heading":"Group"}]}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("A.md"),
        "---\nedge: [\"[[B]]\"]\n---\n## Group\n\n[[Missing]]\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("B.md"),
        "---\nedge: [\"[[A]]\", \"[[C]]\"]\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("C.md"),
        "---\nedge: [\"[[D]]\"]\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("D.md"),
        "---\nedge: [\"[[Missing]]\"]\n---\nEntry.\n",
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    assert_relation_closure_cache_matches_oracle(&index);
    assert_promoted_edges_cache_matches_oracle(&index, &vault);

    let cycle_edges: bool = index
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM relation_edges_expanded
                               WHERE predicate='edge' AND source_path='A.md' AND target_path='B.md')
                    AND EXISTS(SELECT 1 FROM relation_edges_expanded
                               WHERE predicate='edge' AND source_path='B.md' AND target_path='A.md')",
                [],
                |row| row.get(0),
            )
            .unwrap();
    assert!(cycle_edges, "fixture must contain a relation cycle");

    let closure = oracle_relation_closure(&index);
    assert!(closure.contains(&("edge".into(), "A.md".into(), "B.md".into(), 1)));
    assert!(closure.contains(&("edge".into(), "A.md".into(), "C.md".into(), 2)));
    assert!(!closure.contains(&("edge".into(), "A.md".into(), "D.md".into(), 3)));
    assert!(
        !closure
            .iter()
            .any(|(predicate, source, target, _)| predicate == "edge" && source == target)
    );

    let unresolved_relation: bool = index
        .conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM relation_edges_expanded
                  WHERE predicate='edge' AND source_path='D.md'
                    AND target_text='Missing' AND target_path IS NULL)",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        unresolved_relation,
        "fixture must contain an unresolved relation target"
    );

    let promoted = oracle_promoted_edges(&index, &vault);
    assert!(promoted.iter().any(|edge| {
        edge.0 == "promoted" && edge.2 == "A.md" && edge.3.is_none() && edge.4 == "Missing"
    }));
}

#[test]
fn relation_oracles_match_after_predicate_declarations_change() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{"edge":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}}}
            }"#,
        )
        .unwrap();
    let predicates_path = dir.path().join(".notes-app/predicates.json");
    fs::write(
        &predicates_path,
        r#"{
              "edge":{"transitive":true,"max_depth":1},
              "promoted":{"promote":[{"heading":"Group"}]}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("A.md"),
        "---\nedge: [\"[[B]]\"]\n---\n## Group\n\n[[B]]\n\n## Other\n\n[[C]]\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("B.md"),
        "---\nedge: [\"[[C]]\"]\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(dir.path().join("C.md"), "Entry.\n").unwrap();

    let (_index_dir, mut index) = index_for(&dir);
    let vault = Vault::open(dir.path()).unwrap();
    index.sync(&vault).unwrap();
    assert_relation_closure_cache_matches_oracle(&index);
    assert_promoted_edges_cache_matches_oracle(&index, &vault);
    assert!(!oracle_relation_closure(&index).contains(&(
        "edge".into(),
        "A.md".into(),
        "C.md".into(),
        2
    )));

    fs::write(
        &predicates_path,
        r#"{
              "edge":{"transitive":true,"max_depth":2},
              "promoted":{"promote":[{"heading":"Other"}]}
            }"#,
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    index.sync(&vault).unwrap();
    assert_relation_closure_cache_matches_oracle(&index);
    assert_promoted_edges_cache_matches_oracle(&index, &vault);

    let closure = oracle_relation_closure(&index);
    assert!(closure.contains(&("edge".into(), "A.md".into(), "C.md".into(), 2)));
    let promoted = oracle_promoted_edges(&index, &vault);
    assert!(
        promoted
            .iter()
            .any(|edge| { edge.0 == "promoted" && edge.2 == "A.md" && edge.4 == "C" })
    );
    assert!(
        !promoted
            .iter()
            .any(|edge| { edge.0 == "promoted" && edge.2 == "A.md" && edge.4 == "B" })
    );
}

#[test]
fn randomized_edits_match_full_reparse_for_index_caches() {
    let vault_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(vault_dir.path().join(".notes-app/schemas")).unwrap();
    const PREDICATES: &str = r#"{
              "edge":{"inverse":"reverse","transitive":true,"max_depth":3},
              "chain":{"transitive":true,"max_depth":2},
              "represents":{"promote":[{"heading":"Group"}]},
              "selected":{"promote":[{"where":"property(\"owner\") == \"Alpha\" and (today() == \"__today__\" or today() == \"__tomorrow__\")"}]},
              "similar":{"symmetric":true}
            }"#;
    let fixture_today = local_today();
    let fixture_tomorrow = chrono::NaiveDate::parse_from_str(&fixture_today, "%Y-%m-%d")
        .unwrap()
        .succ_opt()
        .unwrap()
        .format("%Y-%m-%d")
        .to_string();
    fs::write(
        vault_dir.path().join(".notes-app/predicates.json"),
        PREDICATES
            .replace("__today__", &fixture_today)
            .replace("__tomorrow__", &fixture_tomorrow),
    )
    .unwrap();
    fs::write(
        vault_dir
            .path()
            .join(".notes-app/schemas/metrics.schema.json"),
        r#"{
              "$id":"metrics",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{
                "represents":{"type":"string","x-notes":{"kind":"link"}},
                "degree":{"type":"number","x-notes":{"formula":"in_degree_distinct"}},
                "backlinks":{"type":"number","x-notes":{"formula":"backlink_count"}}
              }
            }"#,
    )
    .unwrap();

    let mut seed = 42u64;
    for note in 0..4 {
        let source = randomized_note(note, 0, &mut seed);
        if note == 1 {
            assert!(source.starts_with('\u{feff}'));
            assert!(source.contains("\r\n"));
        } else if note == 2 {
            assert!(source.contains("\r\n"));
            assert!(source.replace("\r\n", "").contains('\n'));
        }
        fs::write(
            vault_dir.path().join(format!(
                "{}.md",
                ["Alpha", "Bravo", "Charlie", "Delta"][note]
            )),
            source,
        )
        .unwrap();
    }
    fs::write(vault_dir.path().join("Echo.md"), "# Entry\n").unwrap();

    let (_incremental_dir, mut incremental) = index_for(&vault_dir);
    let (_rebuilt_dir, mut rebuilt) = index_for(&vault_dir);
    let vault = Vault::open(vault_dir.path()).unwrap();
    incremental.sync(&vault).unwrap();
    rebuilt.rebuild(&vault).unwrap();
    assert_query_caches_match_oracles(&incremental);
    assert_query_caches_match_oracles(&rebuilt);
    assert_relation_closure_cache_matches_oracle(&incremental);
    assert_relation_closure_cache_matches_oracle(&rebuilt);
    assert_promoted_edges_cache_matches_oracle(&incremental, &vault);
    assert_promoted_edges_cache_matches_oracle(&rebuilt, &vault);
    assert!(
        oracle_promoted_edges(&incremental, &vault)
            .iter()
            .any(|edge| edge.0 == "selected"),
        "fixture must exercise a where promotion selector"
    );
    assert_eq!(cache_parity_rows(&incremental), cache_parity_rows(&rebuilt));
    assert_file_effective_properties_match_view(&incremental);
    assert_file_effective_properties_match_view(&rebuilt);
    assert_search_matches_oracle(&incremental, &vault);
    assert_search_matches_oracle(&rebuilt, &vault);
    assert_promoted_only_target_degree(&incremental, &vault);
    assert_promoted_only_target_degree(&rebuilt, &vault);
    assert_note_link_metrics_match_view(&incremental, &vault);
    assert_note_link_metrics_match_view(&rebuilt, &vault);
    assert_chain_fixture_reaches_limit(&incremental);
    assert_chain_fixture_reaches_limit(&rebuilt);
    assert_chain_depth_is_bounded(&incremental);
    assert_chain_depth_is_bounded(&rebuilt);

    let mut edit_kinds = 0u8;
    for revision in 1usize..=96 {
        let note = seeded_pick(&mut seed, 4);
        let name = ["Alpha", "Bravo", "Charlie", "Delta"][note];
        let path = vault_dir.path().join(format!("{name}.md"));
        if revision.is_multiple_of(23) {
            if path.exists() {
                fs::remove_file(path).unwrap();
            }
        } else {
            if revision.is_multiple_of(19) {
                fs::write(&path, "").unwrap();
            } else {
                let mut source = if path.exists() {
                    fs::read_to_string(&path).unwrap()
                } else {
                    randomized_note(note, revision, &mut seed)
                };
                if source.is_empty() {
                    source = randomized_note(note, revision, &mut seed);
                }
                edit_kinds |= apply_seeded_text_edits(&mut source, &mut seed);
                fs::write(&path, source).unwrap();
            }
        }
        let vault = Vault::open(vault_dir.path()).unwrap();
        incremental.sync(&vault).unwrap();
        rebuilt.rebuild(&vault).unwrap();

        assert_query_caches_match_oracles(&incremental);
        assert_query_caches_match_oracles(&rebuilt);
        assert_relation_closure_cache_matches_oracle(&incremental);
        assert_relation_closure_cache_matches_oracle(&rebuilt);
        assert_promoted_edges_cache_matches_oracle(&incremental, &vault);
        assert_promoted_edges_cache_matches_oracle(&rebuilt, &vault);
        assert_eq!(
            cache_parity_rows(&incremental),
            cache_parity_rows(&rebuilt),
            "cache parity after edit {revision} to {name}.md"
        );
        assert_file_effective_properties_match_view(&incremental);
        assert_file_effective_properties_match_view(&rebuilt);
        assert_search_matches_oracle(&incremental, &vault);
        assert_search_matches_oracle(&rebuilt, &vault);
        assert_note_link_metrics_match_view(&incremental, &vault);
        assert_note_link_metrics_match_view(&rebuilt, &vault);
        assert_chain_depth_is_bounded(&incremental);
        assert_chain_depth_is_bounded(&rebuilt);
    }
    assert_eq!(
        edit_kinds, 0b111,
        "seed must exercise insert, delete, and replace edits"
    );
}

#[test]
fn full_relation_refresh_clears_stale_rows_when_no_predicates_are_declared() {
    let dir = sample();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    index
            .conn
            .execute(
                "INSERT INTO cache_relation_edges(
                   predicate,origin_key,source_node,target_node,target_text,origin,
                   block_id,byte_start,byte_end
                 ) VALUES('predicate','field','item.md','entry.md','[[entry]]','authored',NULL,NULL,NULL)",
                [],
            )
            .unwrap();

    let predicates = crate::predicates::PredicateRegistry::load(vault.root()).unwrap();
    let tx = index.conn.transaction().unwrap();
    refresh_relation_caches(&tx, &vault, &predicates, None).unwrap();
    tx.commit().unwrap();

    let cached: i64 = index
        .conn
        .query_row("SELECT COUNT(*) FROM cached_relation_edges", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(cached, 0);
}

#[test]
fn relation_assertion_keys_survive_text_inserted_above_the_relation() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"edge":{},"represents":{"promote":[{"heading":"Relevant"}]}}"#,
    )
    .unwrap();
    let before = "---\nedge: \"[[B]]\"\n---\n# Relevant\n\nProse to [[C]].\n";
    let after = "---\nextra: one\nedge: \"[[B]]\"\n---\nIntro line.\n\nMore intro.\n\n# Relevant\n\nProse to [[C]].\n";
    fs::write(dir.path().join("A.md"), before).unwrap();
    fs::write(dir.path().join("B.md"), "# B\n").unwrap();
    fs::write(dir.path().join("C.md"), "# C\n").unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    let keys = |index: &Index| {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT predicate,target_raw,origin,assertion_key FROM relation_edges
                  WHERE source_file_id=(SELECT file_id FROM files WHERE path='A.md')
                  ORDER BY predicate,origin",
            )
            .unwrap();
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
    };
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let first = keys(&index);
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|row| row.3.len() == 32));
    assert_ne!(first[0].3, first[1].3);

    fs::write(dir.path().join("A.md"), after).unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(keys(&index), first);
    let unkeyed: i64 = index
        .conn
        .query_row(
            "SELECT COUNT(*) FROM relation_edges WHERE assertion_key=''",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(unkeyed, 0);
}

#[test]
fn ancestry_and_effective_property_caches_match_views_after_full_and_incremental_sync() {
    let vault_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(vault_dir.path().join(".notes-app")).unwrap();
    fs::write(
        vault_dir.path().join(".notes-app/predicates.json"),
        r#"{
              "edge":{"inverse":"reverse","transitive":true,"max_depth":3},
              "represents":{"promote":[{"heading":"Relevant"}]},
              "similar":{"symmetric":true}
            }"#,
    )
    .unwrap();
    fs::write(
            vault_dir.path().join("A.md"),
            "---\nquality: high\nedge: \"[[B]]\"\nsimilar: \"[[C]]\"\n---\n# Relevant\n\nProse to [[C]].\n",
        )
        .unwrap();
    fs::write(vault_dir.path().join("B.md"), "# Another\n\nbody:: two\n").unwrap();
    fs::write(vault_dir.path().join("C.md"), "# Target\n").unwrap();
    fs::write(
        vault_dir.path().join("D.md"),
        "---\nedge: \"[[E]]\"\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(
        vault_dir.path().join("E.md"),
        "---\nedge: \"[[F]]\"\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(vault_dir.path().join("F.md"), "Entry.\n").unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
    assert_query_caches_match_oracles(&index);
    let untouched_source_edge: i64 = index
        .conn
        .query_row(
            "SELECT edge_id FROM relation_edges
                  WHERE predicate='edge'
                    AND source_file_id=(SELECT file_id FROM files WHERE path='D.md')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let untouched_cached_edge: i64 = index
        .conn
        .query_row(
            "SELECT cache_id FROM cached_relation_edges
                  WHERE predicate='edge' AND source_path='D.md'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let untouched_closure = {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT target_path,depth FROM cached_relation_closure
                  WHERE predicate='edge' AND source_path='D.md' ORDER BY target_path",
            )
            .unwrap();
        stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
    };

    fs::write(
            vault_dir.path().join("A.md"),
            "---\nquality: low\nedge: \"[[C]]\"\nsimilar: \"[[B]]\"\n---\n# Relevant\n\nProse to [[B]].\n\n## Child\n\nleaf:: value\n",
        )
        .unwrap();
    index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
    assert_query_caches_match_oracles(&index);
    assert_eq!(
        index
            .conn
            .query_row(
                "SELECT edge_id FROM relation_edges
                      WHERE predicate='edge'
                        AND source_file_id=(SELECT file_id FROM files WHERE path='D.md')",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        untouched_source_edge,
        "an unrelated source edge should not be rewritten"
    );
    assert_eq!(
        index
            .conn
            .query_row(
                "SELECT cache_id FROM cached_relation_edges
                      WHERE predicate='edge' AND source_path='D.md'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        untouched_cached_edge,
        "an unrelated edge cache row should not be rewritten"
    );
    let current_untouched_closure = {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT target_path,depth FROM cached_relation_closure
                  WHERE predicate='edge' AND source_path='D.md' ORDER BY target_path",
            )
            .unwrap();
        stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
    };
    assert_eq!(current_untouched_closure, untouched_closure);

    fs::remove_file(vault_dir.path().join("A.md")).unwrap();
    index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
    assert_query_caches_match_oracles(&index);
}

/// Edges carry the file ids of both ends, and a scope that goes away takes its edges with it.
#[test]
fn relation_edges_carry_file_ids_and_follow_their_scope() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"link_a":{"inverse":"link_b","promote":[{"heading":"Items"}]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("A.md"),
        "---\nlink_a: \"[[B]]\"\n---\n## Items\n\nSee [[C]] and [[Missing]].\n",
    )
    .unwrap();
    fs::write(dir.path().join("B.md"), "Body.\n").unwrap();
    fs::write(dir.path().join("C.md"), "Body.\n").unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();

    let id_of = |path: &str| -> String {
        index
            .conn
            .query_row("SELECT file_id FROM files WHERE path=?1", [path], |r| {
                r.get(0)
            })
            .unwrap()
    };
    let rows = |index: &Index| -> Vec<(String, Option<String>, String, String)> {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT target_raw, target_file_id, source_file_id, source_scope_id
                   FROM relation_edges ORDER BY target_raw",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let (a, b, c) = (id_of("A.md"), id_of("B.md"), id_of("C.md"));
    let stored = rows(&index);
    assert_eq!(stored.len(), 3, "{stored:?}");
    let target_of = |text: &str| {
        stored
            .iter()
            .find(|row| row.0.contains(text))
            .unwrap_or_else(|| panic!("no edge to {text}: {stored:?}"))
            .clone()
    };
    assert_eq!(target_of("B").1.as_deref(), Some(b.as_str()));
    assert_eq!(target_of("C").1.as_deref(), Some(c.as_str()));
    assert_eq!(target_of("Missing").1, None, "unresolved targets stay NULL");
    assert!(stored.iter().all(|row| row.2 == a));
    assert_eq!(
        target_of("B").3,
        a,
        "front matter edges sit in the file scope"
    );
    assert_ne!(
        target_of("C").3,
        a,
        "promoted edges sit in their block scope"
    );

    // The edge's scope must exist.
    let orphan = index.conn.execute(
        "INSERT INTO relation_edges(predicate,target_raw,origin,source_file_id,source_scope_id,assertion_key)
         VALUES('link_a','x','authored',?1,'no-such-scope','k')",
        [&a],
    );
    assert!(orphan.is_err(), "an edge must name a scope of its own file");

    // Removing the block removes its edges, and the survivors keep their ids.
    fs::write(
        dir.path().join("A.md"),
        "---\nlink_a: \"[[B]]\"\n---\n## Items\n\nNothing here.\n",
    )
    .unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let stored = rows(&index);
    assert_eq!(stored.len(), 1, "{stored:?}");
    assert_eq!(stored[0].1.as_deref(), Some(b.as_str()));

    // Deleting a target note nulls the edge's target id instead of leaving a dangling one.
    fs::remove_file(dir.path().join("B.md")).unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let dangling: i64 = index
        .conn
        .query_row(
            "SELECT COUNT(*) FROM relation_edges e
              WHERE e.target_file_id IS NOT NULL
                AND NOT EXISTS(SELECT 1 FROM files f WHERE f.file_id=e.target_file_id)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(dangling, 0);
}

/// Dropping a promoted link deletes its edge with the block scope before the refresh runs. The
/// note it pointed at must still have its inverse closure refreshed.
#[test]
fn dropping_a_scoped_edge_still_refreshes_the_notes_it_reached() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"up":{"inverse":"down","transitive":true,"max_depth":4,"promote":[{"heading":"Items"}]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("A.md"), "## Items\n\nSee [[B]].\n").unwrap();
    fs::write(dir.path().join("B.md"), "Body.\n").unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let closure = |index: &Index| -> Vec<(String, String, String)> {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT predicate,source_path,target_path FROM cached_relation_closure
                  ORDER BY predicate,source_path,target_path",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    assert_eq!(closure(&index).len(), 2, "up A->B and down B->A");

    fs::write(dir.path().join("A.md"), "## Items\n\nNothing here.\n").unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert!(closure(&index).is_empty(), "{:?}", closure(&index));
    assert_query_caches_match_oracles(&index);
}

/// An assertion written as a property and also promoted from a link is one `both` row; the
/// facet view still shows each origin with its own span.
#[test]
fn an_edge_that_is_authored_and_promoted_is_one_both_row() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"link_a":{"promote":[{"heading":"Items"}]}}"#,
    )
    .unwrap();
    let text = "## Items\n\nlink_a:: [[B]]\n\nlink_a:: [[B]]\n\nOnly promoted [[C]] and [[B]].\n\n## Other\n\nlink_a:: [[C]]\n";
    fs::write(dir.path().join("A.md"), text).unwrap();
    fs::write(dir.path().join("B.md"), "Body.\n").unwrap();
    fs::write(dir.path().join("C.md"), "Body.\n").unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();

    let stored: Vec<(String, String)> = {
        let mut stmt = index
            .conn
            .prepare("SELECT target_raw, origin FROM relation_edges ORDER BY edge_id")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let count = |target: &str, origin: &str| {
        stored
            .iter()
            .filter(|row| row.0.contains(target) && row.1 == origin)
            .count()
    };
    // Each `link_a:: [[B]]` line is both written and promoted; the prose link is promoted only.
    assert_eq!(count("B", "both"), 2, "{stored:?}");
    assert_eq!(count("B", "authored"), 0, "{stored:?}");
    assert_eq!(count("B", "promoted"), 1, "{stored:?}");
    // [[C]] under Items is promoted only; the authored [[C]] sits in another block.
    assert_eq!(count("C", "promoted"), 1, "{stored:?}");
    assert_eq!(count("C", "authored"), 1, "{stored:?}");

    let promotions: i64 = index
        .conn
        .query_row(
            "SELECT COUNT(*) FROM relation_edge_promotions p
               JOIN relation_edges e ON e.edge_id=p.edge_id AND e.origin='both'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(promotions, 2, "every both row keeps its promoted span");
    let facets = |origin: &str| -> i64 {
        index
            .conn
            .query_row(
                "SELECT COUNT(*) FROM relation_edge_facets WHERE origin=?1 AND target_text LIKE '%B%'",
                [origin],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(facets("authored"), 2);
    assert_eq!(facets("promoted"), 3);

    // Dropping the heading leaves only the authored facet, and no promotion row behind.
    fs::write(
        dir.path().join("A.md"),
        text.replace("## Items", "## Things"),
    )
    .unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let left: i64 = index
        .conn
        .query_row("SELECT COUNT(*) FROM relation_edge_promotions", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(left, 0);
    assert_query_caches_match_oracles(&index);
}

#[test]
fn readers_see_the_old_index_until_a_rebuild_commits() {
    let (v, _i, mut idx) = indexed(&[("A.md", "gardens"), ("B.md", "rivers")]);
    let reader = idx.reader().unwrap();
    fs::write(v.path().join("A.md"), "deserts").unwrap();
    let vault = Vault::open(v.path()).unwrap();
    let pending = idx.prepare_rebuild(&vault).unwrap();
    assert_eq!(
        reader.search("gardens", 10).unwrap(),
        ["A.md"],
        "not empty mid-rebuild"
    );
    assert!(reader.search("deserts", 10).unwrap().is_empty());
    pending.commit().unwrap();
    assert_eq!(reader.search("deserts", 10).unwrap(), ["A.md"]);
    assert_eq!(reader.search("rivers", 10).unwrap(), ["B.md"]);
}

#[test]
fn tags_come_from_body_and_front_matter() {
    let (_v, _i, idx) = indexed(&[
        (
            "A.md",
            "---\ntags: [scope/alpha, '#Draft']\n---\nBody #Scope and #idea\n",
        ),
        (
            "B.md",
            "---\ntags: scope, idea\n---\n`#notatag` #scope/beta\n",
        ),
        ("C.md", "#Idea again #idea\n"),
    ]);
    let r = idx.reader().unwrap();
    let tags: Vec<_> = r
        .tags()
        .unwrap()
        .into_iter()
        .map(|t| (t.name, t.notes))
        .collect();
    assert_eq!(
        tags,
        [
            ("Draft".into(), 1),
            ("idea".into(), 3),
            ("Scope".into(), 2), // a tie between spellings goes to the first by sort
            ("scope/alpha".into(), 1),
            ("scope/beta".into(), 1)
        ]
    );
    assert_eq!(r.notes_with_tag("#SCOPE").unwrap(), ["A.md", "B.md"]);
    assert_eq!(r.notes_with_tag("scope/beta").unwrap(), ["B.md"]);
    assert!(
        r.notes_with_tag("proj").unwrap().is_empty(),
        "a tag is not a prefix"
    );
}

#[test]
fn link_suggestions_match_each_word_in_the_name_or_its_folder() {
    let dir = audit_vault(&[("Group/Alpha entry.md", "a"), ("Other/Bravo.md", "b")]);
    let data = tempfile::tempdir().unwrap();
    let (mut index, _) = Index::open(&data.path().join("i.sqlite")).unwrap();
    index
        .sync(&crate::vault::Vault::open(dir.path()).unwrap())
        .unwrap();
    let found = |query: &str| {
        let notes = index.reader().unwrap().suggest_links(query, 10).unwrap();
        notes.into_iter().map(|note| note.path).collect::<Vec<_>>()
    };
    assert_eq!(found("ent alp"), ["Group/Alpha entry.md"]);
    assert_eq!(found("group entry"), ["Group/Alpha entry.md"]);
    assert_eq!(found("group bravo"), Vec::<String>::new());
}

#[test]
fn a_link_field_with_a_range_finds_the_same_notes_as_the_editor() {
    let schema = r#"{
      "$id":"entry",
      "x-notes":{"match":[{"property":"kind","equals":"entry"}]},
      "properties":{"kind":{"type":"string"}}
    }"#;
    let (_v, _i, index) = indexed(&[
        (".notes-app/schemas/entry.schema.json", schema),
        ("Current.md", ""),
        ("Group/Alpha entry.md", "---\nkind: entry\n---\n"),
        ("Group/Alpha entry draft.md", ""),
    ]);
    index
        .conn
        .execute(
            "INSERT INTO concept_labels(entity_id, label, lang, kind, origin)
             SELECT file_id, 'Nickname', '', 'alt', 'catalog' FROM files WHERE title='Alpha entry'",
            [],
        )
        .unwrap();
    let reader = index.reader().unwrap();
    for typed in ["ent alp", "group entry", "nick"] {
        let in_editor = reader.suggest_links(typed, 10).unwrap();
        assert_eq!(in_editor[0].path, "Group/Alpha entry.md", "{typed}");
        let in_field = reader
            .suggest_links_in_range("Current.md", "none", typed, 10, &["entry".into()])
            .unwrap();
        let in_field: Vec<_> = in_field.iter().map(|note| &note.path).collect();
        assert_eq!(in_field, ["Group/Alpha entry.md"], "typed: {typed}");
    }
}

#[test]
fn link_suggestions_use_names_and_aliases() {
    let (_v, _i, idx) = indexed(&[
        (
            "Group/Alternate.md",
            "---\naliases: [Entry of record]\n---\n",
        ),
        ("Entry.md", ""),
        ("Explain 100%.md", ""),
        ("Other.md", "---\naliases: [Entry alias]\n---\n"),
    ]);
    let r = idx.reader().unwrap();
    let got: Vec<_> = r
        .suggest_links("entry", 10)
        .unwrap()
        .into_iter()
        .map(|s| (s.path, s.alias))
        .collect();
    assert_eq!(
        got,
        [
            ("Entry.md".into(), None),
            ("Other.md".into(), Some("Entry alias".into())),
            ("Group/Alternate.md".into(), Some("Entry of record".into())),
        ]
    );
    assert_eq!(
        r.suggest_links("0%", 10).unwrap().len(),
        1,
        "% is not a wildcard"
    );
}

#[test]
fn schema_disambiguation_ranks_only_completion_candidates() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},
              "properties":{
                "fixture_class":{"type":"string"},
                "attribute_a":{"type":"string"},
                "attribute_b":{"type":"string"},
                "link_field":{"type":"string","x-notes":{"kind":"link","disambiguate_by":["attribute_a","attribute_b"]}}
              }
            }"#,
        )
        .unwrap();
    fs::write(
        dir.path().join("Current.md"),
        "---\nfixture_class: fixture_value\nattribute_a: local\nattribute_b: shared\n---\n",
    )
    .unwrap();
    fs::create_dir_all(dir.path().join("A")).unwrap();
    fs::create_dir_all(dir.path().join("M")).unwrap();
    fs::create_dir_all(dir.path().join("Z")).unwrap();
    fs::write(
        dir.path().join("A/Real.md"),
        "---\nattribute_a: other\nattribute_b: shared\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("M/Real.md"),
        "---\nattribute_a: local\nattribute_b: shared\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Z/Real.md"),
        "---\nattribute_a: local\nattribute_b: different\n---\n",
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let before = vault.resolve_link("Real").map(|entry| entry.path.clone());
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let ordinary = reader.suggest_links("real", 10).unwrap();
    let ranked = reader
        .suggest_links_for_note("Current.md", "link_field", "real", 10)
        .unwrap();
    assert_eq!(ordinary[0].path, "A/Real.md");
    assert_eq!(ranked[0].path, "M/Real.md");
    assert_eq!(
        vault.resolve_link("Real").map(|entry| entry.path.clone()),
        before
    );
}

#[test]
fn range_filtered_link_suggestions_preserve_completion_order_and_apply_limit() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/current.schema.json"),
        r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"property":"fixture_class","equals":"current"}]},
              "properties":{
                "fixture_class":{"type":"string"},
                "group":{"type":"string"},
                "link_field":{"type":"string","x-notes":{"kind":"link","disambiguate_by":["group"]}}
              }
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/target.schema.json"),
        r#"{
              "$id":"fixture_target",
              "x-notes":{"match":[{"property":"fixture_class","equals":"target"}]},
              "properties":{"fixture_class":{"type":"string"},"group":{"type":"string"}}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Current.md"),
        "---\nfixture_class: current\ngroup: local\n---\n",
    )
    .unwrap();
    fs::create_dir_all(dir.path().join("0")).unwrap();
    fs::create_dir_all(dir.path().join("A")).unwrap();
    fs::create_dir_all(dir.path().join("M")).unwrap();
    fs::write(
        dir.path().join("0/Alpha.md"),
        "---\nfixture_class: other\ngroup: different\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("A/Alpha.md"),
        "---\nfixture_class: target\ngroup: different\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("M/Alpha.md"),
        "---\nfixture_class: target\ngroup: local\n---\n",
    )
    .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();

    assert_eq!(
        reader
            .suggest_links_for_note("Current.md", "link_field", "alpha", 1)
            .unwrap()[0]
            .path,
        "M/Alpha.md"
    );
    let completion = reader.suggest_links("alpha", 10).unwrap();
    assert_eq!(
        completion
            .iter()
            .filter(|item| item.title == "Alpha")
            .count(),
        3
    );
    let completion_order = completion
        .iter()
        .map(|item| item.path.clone())
        .collect::<Vec<_>>();
    assert_eq!(completion_order, ["0/Alpha.md", "A/Alpha.md", "M/Alpha.md"]);
    let in_range_completion_order = completion
        .into_iter()
        .filter(|item| item.path == "A/Alpha.md" || item.path == "M/Alpha.md")
        .map(|item| item.path)
        .collect::<Vec<_>>();
    assert_eq!(in_range_completion_order, ["A/Alpha.md", "M/Alpha.md"]);
    let unfiltered = reader
        .suggest_links_in_range("Current.md", "none", "alpha", 10, &[])
        .unwrap()
        .into_iter()
        .map(|item| item.path)
        .collect::<Vec<_>>();
    assert_eq!(unfiltered, ["0/Alpha.md", "A/Alpha.md", "M/Alpha.md"]);
    let in_range = reader
        .suggest_links_in_range("Current.md", "none", "alpha", 2, &["fixture_target".into()])
        .unwrap();
    assert_eq!(
        in_range
            .iter()
            .map(|item| item.path.as_str())
            .collect::<Vec<_>>(),
        ["A/Alpha.md", "M/Alpha.md"]
    );
    assert_eq!(
        reader
            .suggest_links_in_range("Current.md", "none", "alpha", 1, &["fixture_target".into()])
            .unwrap()[0]
            .path,
        "A/Alpha.md"
    );
    assert_eq!(
        reader
            .suggest_links_in_range(
                "Current.md",
                "link_field",
                "alpha",
                1,
                &["fixture_target".into()]
            )
            .unwrap()[0]
            .path,
        "M/Alpha.md",
        "the field's policy ranks within the range"
    );
}

#[test]
fn alias_suggestion_labels_use_each_candidates_ordered_link_keys() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/first.schema.json"),
            r#"{
              "$id":"first_schema",
              "x-notes":{"match":[{"property":"fixture_class","equals":"first"}]},
              "properties":{
                "fixture_class":{"type":"string"},
                "attribute_a":{"type":"string"},
                "attribute_b":{"type":"string"},
                "attribute_c":{"type":"string"},
                "attribute_d":{"type":"string"},
                "attribute_e":{"type":"string"},
                "link_one":{"type":"string","x-notes":{"kind":"link","disambiguate_by":["ATTRIBUTE_B","ATTRIBUTE_A","attribute_b"]}},
                "link_two":{"type":"string","x-notes":{"kind":"link","disambiguate_by":["attribute_c","attribute_e","attribute_a"]}}
              }
            }"#,
        )
        .unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/second.schema.json"),
            r#"{
              "$id":"second_schema",
              "x-notes":{"match":[{"property":"fixture_class","equals":"second"}]},
              "properties":{
                "fixture_class":{"type":"string"},
                "attribute_a":{"type":"string"},
                "attribute_b":{"type":"string"},
                "attribute_c":{"type":"string"},
                "attribute_d":{"type":"string"},
                "link_one":{"type":"string","x-notes":{"kind":"link","disambiguate_by":["attribute_c","attribute_b","attribute_d"]}}
              }
            }"#,
        )
        .unwrap();
    fs::write(
            dir.path().join("Alpha.md"),
            "---\nfixture_class: first\nATTRIBUTE_A: 東京\nATTRIBUTE_B: 共有\nATTRIBUTE_C: 共享\nATTRIBUTE_D: shared\naliases: [共同名称]\n---\n",
        )
        .unwrap();
    fs::write(
            dir.path().join("Bravo.md"),
            "---\nfixture_class: second\nATTRIBUTE_A: 東京\nATTRIBUTE_B: 共有\nATTRIBUTE_C: 共享\nATTRIBUTE_D: shared\naliases: [共同名称]\n---\n",
        )
        .unwrap();
    fs::write(
            dir.path().join("Charlie.md"),
            "---\nfixture_class: first\nATTRIBUTE_A: 東京\nATTRIBUTE_B: 共有\nATTRIBUTE_C: 共享\nATTRIBUTE_D: first\naliases: [Asymmetric name]\n---\n",
        )
        .unwrap();
    fs::write(
            dir.path().join("Delta.md"),
            "---\nfixture_class: second\nATTRIBUTE_A: 東京\nATTRIBUTE_B: 共有\nATTRIBUTE_C: 共享\nATTRIBUTE_D: second\naliases: [Asymmetric name]\n---\n",
        )
        .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let suggestions = reader.suggest_links("共同", 10).unwrap();

    let labels = suggestions
        .iter()
        .map(|suggestion| {
            (
                suggestion.path.as_str(),
                serde_json::to_value(suggestion).unwrap()["label"]
                    .as_str()
                    .map(str::to_owned),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        labels,
        [
            (
                "Alpha.md",
                Some("Alpha — ATTRIBUTE_B: 共有, ATTRIBUTE_A: 東京, attribute_c: 共享".into()),
            ),
            (
                "Bravo.md",
                Some("Bravo — attribute_c: 共享, attribute_b: 共有, attribute_d: shared".into()),
            ),
        ]
    );

    let empty_query = reader.suggest_links("", 10).unwrap();
    assert_eq!(
        empty_query
            .iter()
            .filter(|suggestion| suggestion.alias.as_deref() == Some("共同名称"))
            .count(),
        2
    );

    for path in ["Alpha.md", "Bravo.md"] {
        assert!(
            reader
                .property_inspector(path, None, None)
                .unwrap()
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "alias_collision")
        );
    }
    for path in ["Charlie.md", "Delta.md"] {
        assert!(
            !reader
                .property_inspector(path, None, None)
                .unwrap()
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "alias_collision")
        );
    }
}

#[test]
fn a_shared_alias_label_shows_a_number_as_the_note_writes_it() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "link":{"type":"string","x-notes":{"kind":"link","disambiguate_by":["rank"]}}}}"#,
        ),
        ("Alpha.md", "---\nrank: 3\naliases: [Shared]\n---\n"),
        ("Bravo.md", "---\nrank: 4.5\naliases: [Shared]\n---\n"),
    ]);
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let labels = index
        .reader()
        .unwrap()
        .suggest_links("Shared", 10)
        .unwrap()
        .iter()
        .map(|suggestion| serde_json::to_value(suggestion).unwrap()["label"].clone())
        .collect::<Vec<_>>();
    assert_eq!(labels, ["Alpha — rank: 3", "Bravo — rank: 4.5"]);
}

#[test]
fn ambiguous_bare_links_and_duplicate_aliases_are_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/fixture.schema.json"),
        r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},
              "properties":{"link_field":{"type":"string","x-notes":{"kind":"link"}}}
            }"#,
    )
    .unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/alias_fixture.schema.json"),
            r#"{
              "$id":"alias_fixture_schema",
              "x-notes":{"match":[{"property":"fixture_class","equals":"alias_value"}]},
              "properties":{"link_field":{"type":"string","x-notes":{"kind":"link","disambiguate_by":["fixture_attribute"]}}}
            }"#,
        )
        .unwrap();
    fs::create_dir_all(dir.path().join("Alpha")).unwrap();
    fs::create_dir_all(dir.path().join("Beta")).unwrap();
    fs::write(dir.path().join("Alpha/Shared.md"), "One candidate.\n").unwrap();
    fs::write(dir.path().join("Beta/Shared.md"), "Another candidate.\n").unwrap();
    fs::write(
            dir.path().join("Source.md"),
            "---\nfixture_class: fixture_value\n---\n[[Shared]] and [[Alpha/Shared]] and [[Name only]] and [[AliasOnly]].\n",
        )
        .unwrap();
    fs::write(
        dir.path().join("AliasOnly.md"),
        "A note with that file name.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("AliasA.md"),
        "---\naliases: [Common name, Name only, name only]\n---\nFirst.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("AliasB.md"),
        "---\naliases: [Common name]\n---\nSecond.\n",
    )
    .unwrap();
    for (name, attribute, alias) in [
        ("ScopedOne", "value_a", "Scoped name"),
        ("ScopedTwo", "value_b", "Scoped name"),
        ("SameOne", "shared", "Scoped collision"),
        ("SameTwo", "shared", "Scoped collision"),
        ("MissingOne", "present", "Missing value collision"),
        ("MissingTwo", "", "Missing value collision"),
    ] {
        let attribute = if attribute.is_empty() {
            String::new()
        } else {
            format!("fixture_attribute: {attribute}\n")
        };
        fs::write(
            dir.path().join(format!("{name}.md")),
            format!("---\nfixture_class: alias_value\n{attribute}aliases: [{alias}]\n---\nNote.\n"),
        )
        .unwrap();
    }

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let policies = {
        let mut statement = index
            .conn
            .prepare(
                "SELECT disambiguate_json FROM field_rules
                 WHERE key='link_field' AND disambiguate_json!='[]' ORDER BY file_id",
            )
            .unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    assert_eq!(policies, ["[\"fixture_attribute\"]"; 6]);
    let reader = index.reader().unwrap();
    let source = reader.property_inspector("Source.md", None, None).unwrap();
    let ambiguous = source
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ambiguous_link")
        .unwrap();
    assert!(ambiguous.span.is_some());
    assert!(ambiguous.message.contains("Alpha/Shared.md"));
    assert!(ambiguous.message.contains("Beta/Shared.md"));
    let unresolved_alias = source
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "unresolved_alias");
    assert!(unresolved_alias.is_some(), "{:?}", source.diagnostics);
    let unresolved_alias = unresolved_alias.unwrap();
    assert!(
        unresolved_alias.message.contains("[[AliasA|Name only]]"),
        "diagnostics: {:?}",
        source.diagnostics
    );
    assert!(!source.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "unresolved_alias" && diagnostic.message.contains("AliasOnly")
    }));
    for path in ["AliasA.md", "AliasB.md"] {
        let inspector = reader.property_inspector(path, None, None).unwrap();
        assert!(inspector.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "alias_collision" && diagnostic.message.contains("common name")
        }));
    }
    for path in ["ScopedOne.md", "ScopedTwo.md"] {
        let inspector = reader.property_inspector(path, None, None).unwrap();
        assert!(
            !inspector
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "alias_collision")
        );
    }
    for path in ["SameOne.md", "SameTwo.md"] {
        let inspector = reader.property_inspector(path, None, None).unwrap();
        assert!(inspector.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "alias_collision" && diagnostic.message.contains("scoped collision")
        }));
    }
    for path in ["MissingOne.md", "MissingTwo.md"] {
        let inspector = reader.property_inspector(path, None, None).unwrap();
        assert!(inspector.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "alias_collision" && diagnostic.message.contains("fixture_attribute")
        }));
    }
}

#[test]
fn non_string_enum_values_keep_their_type() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/entry.schema.json"),
        r#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{
              "rank":{"type":"integer","enum":[1,2]},"flag":{"type":"boolean","enum":[true]}}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nrank: 2\nflag: true\n---\nEntry.\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();

    let inspector = index
        .reader()
        .unwrap()
        .property_inspector("Alpha.md", None, None)
        .unwrap();
    for (key, expected) in [("rank", Value::from(2)), ("flag", Value::from(true))] {
        let property = inspector.properties.iter().find(|p| p.key == key).unwrap();
        assert_eq!(property.value, Some(expected));
        assert!(
            property.diagnostics.is_empty(),
            "{:?}",
            property.diagnostics
        );
    }
}

#[test]
fn inspector_reports_the_local_value_of_a_combining_field() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/entry.schema.json"),
        r#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{
              "group":{"type":"array","x-notes":{"merge":"union"}}}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\ngroup: [Alpha]\n---\n\n## Entry\ngroup:: [Beta]\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();

    let inspector = index
        .reader()
        .unwrap()
        .property_inspector("Alpha.md", Some(5), None)
        .unwrap();
    let value = |list: &[EffectiveProperty]| {
        list.iter()
            .find(|p| p.key == "group")
            .and_then(|p| p.value.clone())
    };
    assert_eq!(
        value(&inspector.properties),
        Some(serde_json::json!(["Beta", "Alpha"]))
    );
    assert_eq!(value(&inspector.local), Some(serde_json::json!(["Beta"])));
}

#[test]
fn an_unknown_merge_mode_falls_back_to_override_with_a_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/entry.schema.json"),
        r#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{
              "group":{"type":"array","x-notes":{"merge":"Union"}},
              "owner":{"type":"string","x-notes":{"merge":1}},
              "entry":{"type":"string","x-notes":{"merge":"nearest"}}}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();

    let inspector = index
        .reader()
        .unwrap()
        .property_inspector("Alpha.md", None, None)
        .unwrap();
    let mut keys = inspector
        .diagnostics
        .iter()
        .filter(|d| d.code == "unknown_merge_mode")
        .filter_map(|d| d.key.as_deref())
        .collect::<Vec<_>>();
    keys.sort();
    assert_eq!(keys, ["entry", "group", "owner"]);
    assert_eq!(
        index
            .conn
            .query_row(
                "SELECT merge_mode FROM field_rules WHERE key='entry'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "override"
    );
}

#[test]
fn a_two_store_conflict_does_not_spread_to_other_scopes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "## Entry\nstatus:: open\n").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
    catalog
        .set_app_property("Alpha.md", "status", Value::from("done"), &[])
        .unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();

    let count = |sql: &str| -> i64 { index.conn.query_row(sql, [], |row| row.get(0)).unwrap() };
    assert_eq!(
        count("SELECT count(*) FROM properties WHERE key='status'"),
        2
    );
    assert_eq!(count("SELECT count(*) FROM properties WHERE conflict=1"), 0);
}

#[test]
fn markdown_and_catalog_values_conflict_at_the_same_scope() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/fixture.schema.json"),
        r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{"status":{"type":"string","x-notes":{"storage":"markdown"}}}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nstatus: open\n---\nEntry.\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
    catalog
        .set_app_property("Alpha.md", "status", Value::from("done"), &[])
        .unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();

    let inspector = index
        .reader()
        .unwrap()
        .property_inspector(
            "Alpha.md",
            None,
            Some(crate::metadata::PropertyTarget::File),
        )
        .unwrap();
    let status = inspector
        .properties
        .iter()
        .find(|property| property.key == "status")
        .unwrap();
    assert_eq!(status.value, None);
    assert!(status.conflicted);
    assert!(
        status
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "storage_conflict")
    );
}

#[test]
fn derivation_rules_are_read_only_ordered_and_conflicting_rules_are_disabled_per_key() {
    let dir = tempfile::tempdir().unwrap();
    let rules_dir = dir.path().join(".notes-app/rules");
    fs::create_dir_all(&rules_dir).unwrap();
    fs::write(
            rules_dir.join("derive.toml"),
            "[[derive]]\nid='rule_a'\nwhen='property(\"fixture_class\") == \"fixture_value\"'\nset={ field_derived='value_a', field_state='value_automatic' }\n\
             [[derive]]\nid='rule_b'\nwhen='property(\"field_derived\") == \"value_a\"'\nset={ field_chained='value_ready' }\n\
             [[derive]]\nid='rule_c'\nwhen='property(\"fixture_class\") == \"fixture_value\"'\nset={ field_collision='value_left' }\n\
             [[derive]]\nid='rule_d'\nwhen='property(\"fixture_class\") == \"fixture_value\"'\nset={ field_collision='value_right' }\n",
        )
        .unwrap();
    let source = "---\nfixture_class: fixture_value\nfield_state: value_authored\n---\nBody.\n";
    fs::write(dir.path().join("A.md"), source).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let page = index
        .reader()
        .unwrap()
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: vec![QueryFilter {
                    property: "field_derived".into(),
                    operator: QueryOperator::Equal,
                    value: Some(Value::String("value_a".into())),
                }],
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 10,
                today: "2026-12-07".into(),
                note: None,
            },
        )
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    let properties = &page.rows[0].properties;
    let computed = properties
        .iter()
        .find(|property| property.key == "field_derived")
        .unwrap();
    assert_eq!(computed.value, Some(Value::String("value_a".into())));
    assert_eq!(computed.source.as_deref(), Some("rule:rule_a"));
    assert_eq!(
        properties
            .iter()
            .find(|property| property.key == "field_chained")
            .and_then(|property| property.value.as_ref()),
        Some(&Value::String("value_ready".into()))
    );
    let authored = properties
        .iter()
        .find(|property| property.key == "field_state")
        .unwrap();
    assert_eq!(authored.value, Some(Value::String("value_authored".into())));
    assert!(
        authored
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "derived_authored_wins")
    );
    let collision = properties
        .iter()
        .find(|property| property.key == "field_collision")
        .unwrap();
    assert!(collision.value.is_none() && collision.conflicted);
    assert!(
        collision
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "derived_conflict")
    );
    let inspector = index
        .reader()
        .unwrap()
        .property_inspector_with_context(&vault, "A.md", None, None, "2026-12-07")
        .unwrap();
    assert!(inspector.properties.iter().any(|property| {
        property.key == "field_derived" && property.source.as_deref() == Some("rule:rule_a")
    }));
    assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), source);
}

#[test]
fn derived_values_follow_authored_inherited_default_clear_and_conflict_precedence() {
    let dir = tempfile::tempdir().unwrap();
    let schemas_dir = dir.path().join(".notes-app/schemas");
    let rules_dir = dir.path().join(".notes-app/rules");
    fs::create_dir_all(&schemas_dir).unwrap();
    fs::create_dir_all(&rules_dir).unwrap();
    fs::write(
        schemas_dir.join("fixture.schema.json"),
        r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"property":"owner","equals":"Alpha"}]},
              "properties":{
                "item":{"type":"string","default":"value_seed"},
                "group":{"type":"string","default":"value_seed"},
                "status":{"type":"string","default":"value_seed"},
                "entry":{"type":"string","default":"value_seed"}
              }
            }"#,
    )
    .unwrap();
    fs::write(
            rules_dir.join("derive.toml"),
            "[[derive]]\nid='rule_a'\nwhen='property(\"owner\") == \"Alpha\"'\nset={ item='value_derived', group='value_derived', status='value_derived', entry='value_derived' }\n",
        )
        .unwrap();
    fs::write(
            dir.path().join("item.md"),
            "---\nowner: Alpha\ngroup: value_authored\nstatus: \"!unset\"\nentry: value_first\nentry: value_second\n---\n## Heading\n- item\n",
        )
        .unwrap();

    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let file = reader
        .property_inspector_with_context(
            &vault,
            "item.md",
            None,
            Some(crate::metadata::PropertyTarget::File),
            "2026-12-09",
        )
        .unwrap();
    fn property<'a>(
        properties: &'a [crate::metadata::EffectiveProperty],
        key: &str,
    ) -> &'a crate::metadata::EffectiveProperty {
        properties
            .iter()
            .find(|property| property.key == key)
            .unwrap_or_else(|| panic!("missing property {key}"))
    }

    let item = property(&file.properties, "item");
    assert_eq!(item.value, Some(Value::String("value_derived".into())));
    assert_eq!(item.origin, PropertyOrigin::Virtual);
    assert_eq!(item.source.as_deref(), Some("rule:rule_a"));

    let group = property(&file.properties, "group");
    assert_eq!(group.value, Some(Value::String("value_authored".into())));
    assert!(group.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "derived_authored_wins"
            && diagnostic.severity == Some(crate::metadata::DiagnosticSeverity::Info)
    }));

    let status = property(&file.properties, "status");
    assert!(status.value.is_none() && !status.conflicted, "{status:?}");
    assert!(
        !status
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "derived_authored_wins")
    );

    let entry = property(&file.properties, "entry");
    assert!(entry.value.is_none() && entry.conflicted, "{entry:?}");
    assert!(
        !entry
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "derived_authored_wins")
    );

    let blocks = reader
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Blocks,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 100,
                today: "2026-12-09".into(),
                note: None,
            },
        )
        .unwrap();
    let list_item = blocks
        .rows
        .iter()
        .find(|row| row.note == "item.md" && row.kind.as_deref() == Some("list_item"))
        .unwrap();
    let inherited = property(&list_item.properties, "group");
    assert_eq!(
        inherited.value,
        Some(Value::String("value_authored".into()))
    );
    assert!(inherited.inheritance_depth > 0);
    assert!(
        inherited
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "derived_authored_wins")
    );
    let inherited_item = property(&list_item.properties, "item");
    assert_eq!(
        inherited_item.value,
        Some(Value::String("value_derived".into()))
    );
    assert_eq!(inherited_item.origin, PropertyOrigin::Virtual);
    assert!(property(&list_item.properties, "status").value.is_none());
    assert!(property(&list_item.properties, "entry").conflicted);
}

#[test]
fn derivation_failures_are_note_warnings_and_summarized_once_per_note() {
    let dir = tempfile::tempdir().unwrap();
    let rules_dir = dir.path().join(".notes-app/rules");
    fs::create_dir_all(&rules_dir).unwrap();
    fs::write(
            rules_dir.join("derive.toml"),
            "[[derive]]\nid = 'measure_rule'\nwhen = 'property(\"field_measure\") + 1 > 2'\nset = { field_computed = 'ready', field_computed_two = 'ready' }\n",
        )
        .unwrap();
    for name in ["Alpha.md", "Bravo.md"] {
        fs::write(
            dir.path().join(name),
            "---\nfield_measure: text\n---\nEntry.\n",
        )
        .unwrap();
    }
    fs::write(
        dir.path().join("item.md"),
        "---\nfield_measure: 5\n---\nItem.\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let page = reader
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 10,
                today: "2026-12-07".into(),
                note: None,
            },
        )
        .unwrap();
    for path in ["Alpha.md", "Bravo.md"] {
        let row = page.rows.iter().find(|row| row.note == path).unwrap();
        let failed = row
            .properties
            .iter()
            .find(|property| property.key == "field_computed")
            .unwrap();
        assert!(failed.value.is_none());
        assert!(failed.diagnostics.iter().any(|diagnostic| {
            diagnostic.source.as_deref() == Some("rule:measure_rule")
                && diagnostic.severity == Some(crate::metadata::DiagnosticSeverity::Warning)
                && diagnostic.message.contains("could not be evaluated")
        }));
    }
    let summaries = reader.rule_failure_summaries(&vault, "2026-12-07").unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].rule_id, "measure_rule");
    assert_eq!(summaries[0].path, ".notes-app/rules/derive.toml");
    assert_eq!(summaries[0].line, 1);
    assert_eq!(summaries[0].failed_notes, 2);
}

#[test]
fn anchors_list_headings_and_block_ids() {
    let (_v, _i, idx) = indexed(&[(
        "N.md",
        "# Intro\n\nText ^first\n\n## Details\n\n| a |\n| - |\n\n^tbl\n\nAgain ^FIRST\n",
    )]);
    let a = idx.reader().unwrap().anchors("N.md").unwrap();
    let headings: Vec<_> = a
        .headings
        .iter()
        .map(|h| (h.text.as_str(), h.path.as_str(), h.line))
        .collect();
    assert_eq!(
        headings,
        [("Intro", "Intro", 1), ("Details", "Intro#Details", 5)]
    );
    let blocks: Vec<_> = a
        .blocks
        .iter()
        .map(|b| (b.id.as_str(), b.kind.as_str()))
        .collect();
    assert_eq!(
        blocks,
        [("first", "paragraph"), ("tbl", "table")],
        "duplicates are left out"
    );

    let listing = idx.reader().unwrap().blocks("N.md").unwrap();
    assert!(!listing.revision.hash.is_empty());
    assert_eq!(listing.blocks.first().unwrap().kind, "heading");
    assert!(!listing.blocks.first().unwrap().can_make_portable);
    assert!(
        listing
            .blocks
            .iter()
            .all(|block| { block.block.note == "N.md" && !block.block.block_id.is_empty() })
    );
    assert!(
        listing
            .blocks
            .iter()
            .any(|block| block.authored_anchor.as_deref() == Some("tbl"))
    );
    assert!(
        listing
            .blocks
            .iter()
            .find(|block| block.authored_anchor.as_deref() == Some("first"))
            .unwrap()
            .can_move
    );
    assert!(
        !listing
            .blocks
            .iter()
            .find(|block| block.authored_anchor.as_deref() == Some("FIRST"))
            .unwrap()
            .can_make_portable
    );
}

#[test]
fn indexing_recovers_a_portable_anchor_saved_before_its_identity() {
    let vault_dir = tempfile::tempdir().unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let original = "A paragraph.\n";
    let analysis = analyze(original);
    let fingerprint = crate::metadata::block_fingerprints("A.md", original, &analysis)[0].clone();
    let anchor = crate::metadata::portable_anchor(&fingerprint, 0).unwrap();
    fs::write(
        vault_dir.path().join("A.md"),
        format!("A paragraph. ^{anchor}\n"),
    )
    .unwrap();
    let catalog = Catalog::open(vault_dir.path(), &index_dir.path().join("device.json")).unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();

    index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();

    let blocks = index.reader().unwrap().blocks("A.md").unwrap();
    assert_eq!(blocks.blocks.len(), 1);
    assert_eq!(
        catalog.identity_for(&fingerprint).unwrap().as_ref(),
        Some(&blocks.blocks[0].block.block_id)
    );
    assert!(
        !blocks.blocks[0]
            .block
            .block_id
            .starts_with(crate::catalog::PROVISIONAL_PREFIX)
    );
}

#[test]
fn front_matter_queries() {
    let (_v, _i, idx) = indexed(&[
        (
            "A.md",
            "---\nfield_state: Done\nfield_number: 4\ndraft: false\nup: \"[[Home]]\"\n---\n",
        ),
        (
            "B.md",
            "---\nfield_state: [done, review]\n\"odd \\\" key\": 1\n---\n",
        ),
        ("C.md", "---\nfield_state: open\n---\n"),
        ("D.md", "---\nbad: [unclosed\n---\n"),
        ("E.md", "no front matter"),
    ]);
    let r = idx.reader().unwrap();
    assert_eq!(
        r.notes_with_property("field_state", None).unwrap(),
        ["A.md", "B.md", "C.md"]
    );
    assert_eq!(
        r.notes_with_property("field_state", Some("done")).unwrap(),
        ["A.md", "B.md"]
    );
    assert_eq!(
        r.notes_with_property("field_number", Some("4")).unwrap(),
        ["A.md"]
    );
    assert_eq!(
        r.notes_with_property("draft", Some("false")).unwrap(),
        ["A.md"]
    );
    assert_eq!(r.notes_with_property("odd \" key", None).unwrap(), ["B.md"]);
    let keys: Vec<_> = r
        .property_keys()
        .unwrap()
        .into_iter()
        .map(|k| (k.key, k.notes))
        .collect();
    assert_eq!(keys[0], ("field_state".into(), 3));
    assert_eq!(
        r.property_values("field_state", 10).unwrap(),
        ["Done", "done", "open", "review"]
    );
}

#[test]
fn catalog_properties_and_schema_union_survive_index_sync() {
    let vault_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(vault_dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            vault_dir.path().join("A.md"),
            "---\nfixture_class: fixture_value\nfixture_labels: [value_root]\n---\n# Parent\nfixture_labels:: [value_child]\n\n## Child\nbody paragraph\n",
        )
        .unwrap();
    fs::write(
            vault_dir
                .path()
                .join(".notes-app/schemas/fixture_schema.schema.json"),
            r#"{
              "$id": "fixture_schema",
              "x-notes": {"match": [{"property":"fixture_class","equals":"fixture_value"}]},
              "properties": {
                "fixture_labels": {"type": "array", "items": {"type": "string"}, "x-notes": {"merge": "union"}},
                "fixture_number": {"type": "number", "x-notes": {"storage": "app"}}
              }
            }"#,
        )
        .unwrap();

    let vault = Vault::open(vault_dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(vault_dir.path(), &local.path().join("device.json")).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let target_id: String = index
        .conn
        .query_row(
            "SELECT b.block_id FROM blocks b JOIN files f ON f.file_id=b.file_id
                 WHERE f.path='A.md' AND b.line_start=9",
            [],
            |row| row.get(0),
        )
        .unwrap();

    let first = catalog
        .set_app_property(&target_id, "fixture_number", Value::from(3), &[])
        .unwrap();
    assert_eq!(first.value, Some(Value::from(3)));
    let second = catalog
        .set_app_property(&target_id, "fixture_number", Value::from(4), &first.heads)
        .unwrap();
    assert!(!second.conflicted);
    assert_eq!(second.value, Some(Value::from(4)));

    index.sync_with_catalog(&vault, &catalog).unwrap();
    let current_target_id: String = index
        .conn
        .query_row(
            "SELECT b.block_id FROM blocks b JOIN files f ON f.file_id=b.file_id
                 WHERE f.path='A.md' AND b.line_start=9",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_ne!(current_target_id, target_id);
    let properties = index
        .reader()
        .unwrap()
        .effective_properties(&current_target_id)
        .unwrap();
    let merged_field = properties
        .iter()
        .find(|property| property.key == "fixture_labels")
        .unwrap();
    assert_eq!(
        merged_field.value,
        Some(serde_json::json!(["value_child", "value_root"]))
    );
    assert_eq!(merged_field.inheritance_depth, 2);
    let app_number = properties
        .iter()
        .find(|property| property.key == "fixture_number")
        .unwrap();
    assert_eq!(app_number.value.as_ref().and_then(Value::as_f64), Some(4.0));
    assert_eq!(app_number.origin, PropertyOrigin::Catalog);
}

#[test]
fn catalog_unset_stops_inheritance_and_remove_resumes_it_in_views_and_cache() {
    let vault_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(vault_dir.path().join(".notes-app/schemas")).unwrap();
    fs::create_dir_all(vault_dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        vault_dir.path().join("A.md"),
        "## Heading\nbody paragraph\n",
    )
    .unwrap();
    fs::write(
            vault_dir
                .path()
                .join(".notes-app/schemas/fixture.schema.json"),
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{"field_value":{"type":"string","x-notes":{"storage":"app"}},"field_has_root":{"type":"boolean","x-notes":{"formula":"any(structural_children where property(\"field_value\") == \"root\")"}}}}"#,
        )
        .unwrap();
    fs::write(
            vault_dir.path().join(".notes-app/views/inherited.json"),
            r#"{"id":"inherited","name":"Inherited","kind":"list","source":{"where":"property(\"field_has_root\") == true"}}"#,
        )
        .unwrap();

    let vault = Vault::open(vault_dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(vault_dir.path(), &local.path().join("device.json")).unwrap();
    let file_id = catalog.ensure_note_identity("A.md").unwrap();
    catalog
        .set_app_property(&file_id, "field_value", Value::from("root"), &[])
        .unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let heading_id = index
        .reader()
        .unwrap()
        .blocks("A.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id;

    let child = catalog
        .set_app_property(&heading_id, "field_value", Value::from("child"), &[])
        .unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let heading_id = index
        .reader()
        .unwrap()
        .blocks("A.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id;
    assert!(!heading_id.starts_with(crate::catalog::PROVISIONAL_PREFIX));
    let view_has_root_child = |index: &Index| {
        index
            .reader()
            .unwrap()
            .run_saved_view(
                &vault,
                &crate::views::SavedViewRequest {
                    id: "inherited".into(),
                    focused_note: None,
                    cursor: None,
                    page_size: 100,
                    today: "2026-12-12".into(),
                    view: None,
                    overrides: None,
                },
            )
            .unwrap()
            .page
            .rows
            .iter()
            .any(|row| row.note == "A.md")
    };
    assert!(!view_has_root_child(&index));
    let unset = catalog
        .set_app_property(
            &heading_id,
            "field_value",
            serde_json::json!({"unset":true}),
            &child.heads,
        )
        .unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    assert!(!view_has_root_child(&index), "the view fell through unset");
    let sql_value = |index: &Index, table: &str| {
        let sql = format!(
            "SELECT COALESCE(value_json,value_text) FROM {table} WHERE scope_id=?1 AND key='field_value'"
        );
        let value: Option<String> = index
            .conn
            .query_row(&sql, [&heading_id], |row| row.get(0))
            .optional()
            .unwrap()
            .flatten();
        value.map(|value| serde_json::from_str(&value).unwrap_or(Value::String(value)))
    };

    for table in ["effective_properties", "cache_effective_properties"] {
        assert_ne!(
            sql_value(&index, table).as_ref().and_then(Value::as_str),
            Some("root"),
            "{table} fell through unset"
        );
    }
    let blocked = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap()
        .into_iter()
        .find(|property| property.key == "field_value")
        .unwrap();
    assert_eq!(blocked.value, None);

    let removed = catalog
        .set_app_property(
            &heading_id,
            "field_value",
            serde_json::json!({"remove":true}),
            &unset.heads,
        )
        .unwrap();
    assert_eq!(removed.value, None);
    index.sync_with_catalog(&vault, &catalog).unwrap();
    for table in ["effective_properties", "cache_effective_properties"] {
        assert_eq!(
            sql_value(&index, table),
            Some(Value::from("root")),
            "{table} did not resume inheritance"
        );
    }
    let resumed = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap()
        .into_iter()
        .find(|property| property.key == "field_value")
        .unwrap();
    assert_eq!(resumed.value, Some(Value::from("root")));
    assert!(
        view_has_root_child(&index),
        "the view did not see resumed inheritance"
    );
}

/// The value and type of one property on a note, and the same one read at its first block.
fn on_the_note_and_in_a_block(
    index: &Index,
    path: &str,
    key: &str,
) -> [(Option<Value>, PropertyType); 2] {
    let reader = index.reader().unwrap();
    let file_id: String = reader
        .conn
        .query_row("SELECT file_id FROM files WHERE path=?1", [path], |row| {
            row.get(0)
        })
        .unwrap();
    let block_id = reader.blocks(path).unwrap().blocks[0]
        .block
        .block_id
        .clone();
    [
        reader.note_properties(&file_id).unwrap(),
        reader.effective_properties(&block_id).unwrap(),
    ]
    .map(|properties| {
        let property = properties.into_iter().find(|p| p.key == key).unwrap();
        (property.value, property.value_type)
    })
}

#[test]
fn a_field_without_a_type_reads_the_same_on_a_note_and_in_its_blocks() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "effort":{"x-notes":{"merge":"max"}},"size":{}}}"#,
        ),
        ("Alpha.md", "---\neffort: 3\nsize: 4\n---\nEntry.\n"),
    ]);
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    for (key, value) in [("effort", 3), ("size", 4)] {
        let [note, block] = on_the_note_and_in_a_block(&index, "Alpha.md", key);
        assert_eq!(note, (Some(Value::from(value)), PropertyType::Number));
        assert_eq!(note, block);
    }
}

#[test]
fn a_cleared_app_value_reads_as_no_value_on_a_note_and_in_its_blocks() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "status":{"type":"string","x-notes":{"storage":"app"}}}}"#,
        ),
        ("Alpha.md", "Entry.\n"),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
    let file_id = catalog.ensure_note_identity("Alpha.md").unwrap();
    catalog
        .set_app_property(&file_id, "status", serde_json::json!({"unset":true}), &[])
        .unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let [note, block] = on_the_note_and_in_a_block(&index, "Alpha.md", "status");
    assert_eq!(note.0, None);
    assert_eq!(note, block);
}

#[test]
fn block_app_value_stays_orphaned_after_catalog_append_failure_and_identical_paste() {
    let vault_dir = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let source = "\u{feff}# Group A\r\n\r\nAlpha.\r\n";
    fs::write(vault_dir.path().join("item.md"), source).unwrap();
    let source_bytes = fs::read(vault_dir.path().join("item.md")).unwrap();
    let catalog_path = local.path().join("device.json");
    let catalog = Catalog::open(vault_dir.path(), &catalog_path).unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    let vault = Vault::open(vault_dir.path()).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();

    let fingerprint =
        crate::metadata::block_fingerprints("item.md", source, &crate::markdown::analyze(source))
            .into_iter()
            .find(|fingerprint| fingerprint.kind == "paragraph")
            .unwrap();
    let provisional = index
        .reader()
        .unwrap()
        .blocks("item.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.kind == "paragraph")
        .unwrap()
        .block
        .block_id;
    assert!(provisional.starts_with(crate::catalog::PROVISIONAL_PREFIX));
    catalog
        .set_app_property(&provisional, "status", Value::from("ready"), &[])
        .unwrap();
    assert_eq!(
        fs::read(vault_dir.path().join("item.md")).unwrap(),
        source_bytes
    );
    let old_id = catalog.identity_for(&fingerprint).unwrap().unwrap();
    index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();

    let deleted = "\u{feff}# Group A\r\n\r\n";
    fs::write(vault_dir.path().join("item.md"), deleted).unwrap();
    let pending = index
        .prepare_sync_with_catalog(
            &Vault::open(vault_dir.path()).unwrap(),
            SyncScope::Full,
            &catalog,
        )
        .unwrap();
    drop(pending);
    assert_eq!(
        catalog.identity_for(&fingerprint).unwrap(),
        Some(old_id.clone())
    );
    assert!(
        index
            .reader()
            .unwrap()
            .blocks("item.md")
            .unwrap()
            .blocks
            .iter()
            .any(|block| block.block.block_id == old_id)
    );

    // A folder where the device's list belongs makes recording the loss fail.
    let unbound = local.path().join("unbound-identities.json");
    fs::create_dir(&unbound).unwrap();
    assert!(
        index
            .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
            .is_err()
    );
    fs::remove_dir(&unbound).unwrap();
    let block_remained_after_append_failure = index
        .reader()
        .unwrap()
        .blocks("item.md")
        .unwrap()
        .blocks
        .iter()
        .any(|block| block.block.block_id == old_id);

    let report = index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();
    let retry_reported_orphan = report
        .identity_reviews
        .iter()
        .any(|review| review.block_id == old_id);
    let identity_was_orphaned = catalog.identity_for(&fingerprint).unwrap().is_none();
    drop(catalog);

    let catalog = Catalog::open(vault_dir.path(), &catalog_path).unwrap();
    // Pasted into a note that has changed since: the very same whole text would be the
    // recorded revision, and would bring the old ID back.
    fs::write(
        vault_dir.path().join("item.md"),
        format!("{source}\nfresh entry\n"),
    )
    .unwrap();
    index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();
    let pasted_id = index
        .reader()
        .unwrap()
        .blocks("item.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.kind == "paragraph")
        .unwrap()
        .block
        .block_id;
    let pasted_id_is_provisional = pasted_id.starts_with(crate::catalog::PROVISIONAL_PREFIX);
    let pasted_id_is_new = pasted_id != old_id;
    assert_eq!(
        catalog.app_property(&old_id, "status").value,
        Some(Value::from("ready"))
    );
    let pasted_value = catalog.app_property(&pasted_id, "status").value;
    assert_eq!(
        (
            block_remained_after_append_failure,
            retry_reported_orphan,
            identity_was_orphaned,
            pasted_id_is_provisional,
            pasted_id_is_new,
            pasted_value,
        ),
        (true, true, true, true, true, None),
        "a failed orphan append must roll back indexing, and a retry must keep the old app value off identical pasted text"
    );

    assert_eq!(
        catalog
            .confirm_identity_relink(&fingerprint, &fingerprint)
            .unwrap(),
        old_id
    );
    index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();
    let confirmed_id = index
        .reader()
        .unwrap()
        .blocks("item.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.kind == "paragraph")
        .unwrap()
        .block
        .block_id;
    assert_eq!(confirmed_id, old_id);
}

#[test]
fn external_anchor_move_is_suggested_then_keeps_id_after_confirmation() {
    let vault_dir = tempfile::tempdir().unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let source = "old wording ^move-me\n";
    fs::write(vault_dir.path().join("A.md"), source).unwrap();
    let old_fingerprint = block_fingerprints("A.md", source, &analyze(source))[0].clone();
    let catalog = Catalog::open(vault_dir.path(), &local_dir.path().join("device.json")).unwrap();
    let old_id = catalog.mint_identity(&old_fingerprint).unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
    index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();

    fs::write(vault_dir.path().join("A.md"), "").unwrap();
    let moved_source = "new wording ^move-me\n";
    fs::write(vault_dir.path().join("B.md"), moved_source).unwrap();
    let target_fingerprint =
        block_fingerprints("B.md", moved_source, &analyze(moved_source))[0].clone();
    let report = index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();
    let review = report
        .identity_reviews
        .iter()
        .find(|review| review.block_id == old_id)
        .expect("the removed durable block is reported");
    assert!(review.probable_move);
    assert_eq!(review.candidates.len(), 1);
    let candidate = &review.candidates[0];
    assert_eq!(candidate.path, "B.md");
    assert_eq!(candidate.matched_by, IdentityMatch::AuthoredAnchor);
    assert_ne!(candidate.block_id, old_id);

    catalog
        .confirm_identity_relink(&review.fingerprint, &target_fingerprint)
        .unwrap();
    index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();
    assert_eq!(
        index
            .reader()
            .unwrap()
            .block_location(&old_id)
            .unwrap()
            .map(|location| location.path),
        Some("B.md".into())
    );
}

fn audit_vault(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, contents) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    dir
}

fn audit_query(dir: &tempfile::TempDir, vault: &Vault, formulas: &[&str]) -> QueryPage {
    let (_index_dir, mut index) = index_for(dir);
    index.sync(vault).unwrap();
    index
        .reader()
        .unwrap()
        .query(
            vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: formulas.iter().map(|id| id.to_string()).collect(),
                cursor: None,
                page_size: 100,
                today: "2026-12-12".into(),
                note: None,
            },
        )
        .unwrap()
}

fn audit_row<'a>(page: &'a QueryPage, note: &str) -> &'a QueryRow {
    page.rows.iter().find(|row| row.note == note).unwrap()
}

fn formula_precedence_fixture() -> (tempfile::TempDir, Vault, tempfile::TempDir, Index) {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "field_base":{"type":"number"},
                  "field_alpha":{"type":"string","x-notes":{"formula":"property(\"field_collision\")"}},
                  "field_scaled":{"type":"number","default":77,"x-notes":{"formula":"property(\"field_base\") * 2"}},
                  "field_authored_formula":{"type":"number","x-notes":{"formula":"1 / 0"}},
                  "field_app_formula":{"type":"number","x-notes":{"storage":"app","formula":"1 / 0"}},
                  "field_null_formula":{"type":"string","default":"value_seed","x-notes":{"formula":"property(\"field_missing\")"}},
                  "field_empty_formula":{"type":"string","default":"value_seed","x-notes":{"formula":"\"\""}},
                  "field_unicode_formula":{"type":"string","x-notes":{"formula":"\"café 😀\""}},
                  "field_collision":{"type":"string","default":"value_seed","x-notes":{"formula":"\"value_formula\""}},
                  "field_nearest_scaled":{"type":"number","x-notes":{"formula":"nearest(\"relation_a\", \"field_scaled\")"}},
                  "field_nearest_authored":{"type":"number","x-notes":{"formula":"nearest(\"relation_a\", \"field_authored_formula\")"}},
                  "field_nearest_app":{"type":"number","x-notes":{"formula":"nearest(\"relation_a\", \"field_app_formula\")"}},
                  "field_nearest_null":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_null_formula\")"}},
                  "field_nearest_empty":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_empty_formula\")"}},
                  "field_nearest_unicode":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_unicode_formula\")"}},
                  "field_nearest_collision":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"field_collision\")"}},
                  "relation_a":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}}
                }}"#,
        ),
        (
            ".notes-app/predicates.json",
            r#"{"relation_a":{"transitive":true,"max_depth":3}}"#,
        ),
        (
            ".notes-app/rules/derive.toml",
            "[[derive]]\nid='rule_a'\nwhen='true'\nset={field_collision='value_rule'}\n",
        ),
        (
            "Current.md",
            "---\nfield_base: 2\nfield_authored_formula: 11\nrelation_a: [\"[[Linked]]\"]\n---\n\n## Section\n\nText.\n",
        ),
        (
            "Linked.md",
            "\u{feff}---\r\nfield_base: 3\r\nfield_authored_formula: 12\r\n---\r\n\r\n## Section\r\n\r\nText.\r\n",
        ),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let state = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &state.path().join("device.json")).unwrap();
    for (note, value) in [("Current.md", 21), ("Linked.md", 22)] {
        let note_id = catalog.ensure_note_identity(note).unwrap();
        catalog
            .set_app_property(&note_id, "field_app_formula", Value::from(value), &[])
            .unwrap();
    }
    let (index_dir, mut index) = index_for(&dir);
    index.sync_with_catalog(&vault, &catalog).unwrap();
    (dir, vault, index_dir, index)
}

fn formula_precedence_page(index: &Index, vault: &Vault, formulas: &[&str]) -> QueryPage {
    index
        .reader()
        .unwrap()
        .query(
            vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: formulas.iter().map(|formula| (*formula).into()).collect(),
                cursor: None,
                page_size: 20,
                today: "2026-12-12".into(),
                note: None,
            },
        )
        .unwrap()
}

fn formula_test_property<'a>(
    row: &'a QueryRow,
    key: &str,
) -> &'a crate::metadata::EffectiveProperty {
    row.properties
        .iter()
        .find(|property| property.key == key)
        .unwrap_or_else(|| panic!("missing {key} on {}", row.note))
}

#[test]
fn schema_formulas_are_derived_on_current_and_linked_notes() {
    let (_dir, vault, _index_dir, index) = formula_precedence_fixture();
    let page = formula_precedence_page(&index, &vault, &["field_scaled", "field_nearest_scaled"]);
    let current = audit_row(&page, "Current.md");
    let linked = audit_row(&page, "Linked.md");

    assert_eq!(
        formula_test_property(current, "field_scaled").value,
        Some(Value::from(4.0))
    );
    assert_eq!(
        formula_test_property(current, "field_scaled")
            .source
            .as_deref(),
        Some("formula")
    );
    assert_eq!(
        formula_test_property(linked, "field_scaled").value,
        Some(Value::from(6.0))
    );
    assert_eq!(
        formula_test_property(linked, "field_scaled")
            .source
            .as_deref(),
        Some("formula")
    );
    assert_eq!(
        current.formulas["field_nearest_scaled"].value,
        FormulaValue::Number(6.0)
    );
    assert!(current.formulas["field_scaled"].diagnostics.is_empty());
}

#[test]
fn authored_and_app_values_override_formulas_on_current_and_linked_notes() {
    let (_dir, vault, _index_dir, index) = formula_precedence_fixture();
    let page = formula_precedence_page(
        &index,
        &vault,
        &[
            "field_authored_formula",
            "field_app_formula",
            "field_nearest_authored",
            "field_nearest_app",
        ],
    );
    for (note, authored, app) in [("Current.md", 11, 21), ("Linked.md", 12, 22)] {
        let row = audit_row(&page, note);
        for (key, expected) in [
            ("field_authored_formula", authored),
            ("field_app_formula", app),
        ] {
            assert_eq!(
                row.formulas[key].value,
                FormulaValue::Number(expected as f64)
            );
            assert!(row.formulas[key].diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "derived_authored_wins"
                    && diagnostic.severity == FormulaSeverity::Info
                    && diagnostic.message.contains(key)
            }));
            assert!(
                !row.formulas[key]
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "division_by_zero")
            );
            let property = row
                .properties
                .iter()
                .find(|property| property.key == key)
                .unwrap();
            assert_eq!(property.value, Some(Value::from(expected)));
            assert!(property.diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "derived_authored_wins"
                    && diagnostic.severity == Some(DiagnosticSeverity::Info)
                    && diagnostic.message.contains(key)
            }));
        }
    }
    let current = audit_row(&page, "Current.md");
    assert_eq!(
        current.formulas["field_nearest_authored"].value,
        FormulaValue::Number(12.0)
    );
    assert_eq!(
        current.formulas["field_nearest_app"].value,
        FormulaValue::Number(22.0)
    );

    let blocks = index
        .reader()
        .unwrap()
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Blocks,
                filters: Vec::new(),
                formula_ids: vec!["field_authored_formula".into(), "field_app_formula".into()],
                cursor: None,
                page_size: 20,
                today: "2026-12-12".into(),
                note: Some("Current.md".into()),
            },
        )
        .unwrap();
    let inherited = blocks.rows.first().unwrap();
    assert_eq!(inherited.note, "Current.md");
    for (key, expected) in [
        ("field_authored_formula", 11.0),
        ("field_app_formula", 21.0),
    ] {
        assert_eq!(
            inherited.formulas[key].value,
            FormulaValue::Number(expected)
        );
        assert!(inherited.properties.iter().any(|property| {
            property.key == key
                && property.inheritance_depth > 0
                && property.value == Some(Value::from(expected as i64))
                && property.diagnostics.iter().any(|diagnostic| {
                    diagnostic.code == "derived_authored_wins"
                        && diagnostic.severity == Some(DiagnosticSeverity::Info)
                })
        }));
    }
}

#[test]
fn null_schema_formulas_leave_seed_defaults_on_current_and_linked_notes() {
    let (_dir, vault, _index_dir, index) = formula_precedence_fixture();
    let page = formula_precedence_page(
        &index,
        &vault,
        &["field_null_formula", "field_nearest_null"],
    );
    for note in ["Current.md", "Linked.md"] {
        let row = audit_row(&page, note);
        let property = row
            .properties
            .iter()
            .find(|property| property.key == "field_null_formula")
            .unwrap();
        assert_eq!(property.value, Some(Value::String("value_seed".into())));
        assert_eq!(property.origin, PropertyOrigin::Default);
        assert_eq!(
            row.formulas["field_null_formula"].value,
            FormulaValue::Text("value_seed".into())
        );
    }
    assert_eq!(
        audit_row(&page, "Current.md").formulas["field_nearest_null"].value,
        FormulaValue::Null
    );
}

#[test]
fn empty_and_unicode_schema_formula_values_survive_nearest_on_linked_notes() {
    let (_dir, vault, _index_dir, index) = formula_precedence_fixture();
    let page = formula_precedence_page(
        &index,
        &vault,
        &[
            "field_empty_formula",
            "field_unicode_formula",
            "field_nearest_empty",
            "field_nearest_unicode",
        ],
    );
    for note in ["Current.md", "Linked.md"] {
        let row = audit_row(&page, note);
        for (key, expected) in [
            ("field_empty_formula", ""),
            ("field_unicode_formula", "café 😀"),
        ] {
            let property = formula_test_property(row, key);
            assert_eq!(property.value, Some(Value::String(expected.into())));
            assert_eq!(property.source.as_deref(), Some("formula"));
            assert_eq!(row.formulas[key].value, FormulaValue::Text(expected.into()));
        }
    }
    let current = audit_row(&page, "Current.md");
    assert_eq!(
        current.formulas["field_nearest_empty"].value,
        FormulaValue::Text(String::new())
    );
    assert_eq!(
        current.formulas["field_nearest_unicode"].value,
        FormulaValue::Text("café 😀".into())
    );
}

#[test]
fn disagreeing_schema_formulas_and_rules_conflict_on_current_and_linked_notes() {
    let (_dir, vault, _index_dir, index) = formula_precedence_fixture();
    let page = formula_precedence_page(
        &index,
        &vault,
        &["field_collision", "field_nearest_collision"],
    );
    for note in ["Current.md", "Linked.md"] {
        let row = audit_row(&page, note);
        let property = row
            .properties
            .iter()
            .find(|property| property.key == "field_collision")
            .unwrap();
        assert!(
            property.value.is_none() && property.conflicted,
            "{property:?}"
        );
        assert!(property.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "derived_conflict"
                && diagnostic.severity == Some(DiagnosticSeverity::Error)
        }));
        assert_eq!(row.formulas["field_collision"].value, FormulaValue::Null);
        assert!(
            row.formulas["field_collision"]
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "derived_conflict")
        );
    }
    let nearest = &audit_row(&page, "Current.md").formulas["field_nearest_collision"];
    assert_eq!(nearest.value, FormulaValue::Null);
    assert!(nearest.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "nearest_candidate_conflict" && diagnostic.message.contains("Linked.md")
    }));
}

#[test]
fn formulas_read_rule_formula_conflicts_as_null_regardless_of_key_order() {
    let (_dir, vault, _index_dir, index) = formula_precedence_fixture();
    let page = formula_precedence_page(&index, &vault, &["field_alpha", "field_collision"]);

    for note in ["Current.md", "Linked.md"] {
        let row = audit_row(&page, note);
        assert_eq!(
            row.formulas["field_collision"].value,
            FormulaValue::Null,
            "{note}"
        );
        assert_eq!(
            row.formulas["field_alpha"].value,
            FormulaValue::Null,
            "{note}"
        );
        assert!(
            row.properties
                .iter()
                .all(|property| { property.key != "field_alpha" || property.value.is_none() }),
            "{note}"
        );
        let collision = formula_test_property(row, "field_collision");
        assert!(collision.conflicted && collision.value.is_none(), "{note}");
    }
}

#[cfg(unix)]
#[test]
fn a_linked_note_that_is_not_indexed_nulls_the_rollup_instead_of_failing_the_query() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "relation_a":{"type":"string","x-notes":{"kind":"link"}},
                  "ready":{"type":"number","x-notes":{"formula":"count(outgoing(\"relation_a\") where true)"}}
                }}"#,
        ),
        (".notes-app/predicates.json", r#"{"relation_a":{}}"#),
        ("Alpha.md", "---\nrelation_a: \"[[Evicted]]\"\n---\n"),
        ("Evicted.md", "evicted\n"),
    ]);
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(
        dir.path().join("Evicted.md"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let page = audit_query(&dir, &vault, &["ready"]);
    let cell = &audit_row(&page, "Alpha.md").formulas["ready"];
    assert_eq!(cell.value, FormulaValue::Null);
    assert_eq!(cell.diagnostics[0].code, "candidate_unavailable");
}

#[cfg(unix)]
#[test]
fn nearest_reports_the_unreadable_notes_it_skipped() {
    use std::os::unix::fs::PermissionsExt;
    let names = ["B1", "B2", "B3", "B4", "B5", "B6"];
    let links = names.map(|name| format!("\"[[{name}]]\"")).join(", ");
    let alpha = format!("---\nrelation_a: [{links}]\n---\n");
    let paths = names.map(|name| format!("{name}.md"));
    let mut files = vec![
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "relation_a":{"type":"array","items":{"type":"string"},"x-notes":{"kind":"link"}},
                  "near":{"type":"string","x-notes":{"formula":"nearest(\"relation_a\", \"base\")"}}
                }}"#,
        ),
        (".notes-app/predicates.json", r#"{"relation_a":{}}"#),
        ("Alpha.md", alpha.as_str()),
    ];
    files.extend(paths.iter().map(|path| (path.as_str(), "body\n")));
    let dir = audit_vault(&files);
    for path in &paths {
        fs::set_permissions(dir.path().join(path), fs::Permissions::from_mode(0o000)).unwrap();
    }
    let vault = Vault::open(dir.path()).unwrap();
    let page = audit_query(&dir, &vault, &["near"]);
    let diagnostics = &audit_row(&page, "Alpha.md").formulas["near"].diagnostics;
    let [skipped] = diagnostics.as_slice() else {
        panic!("expected one diagnostic: {diagnostics:?}");
    };
    assert_eq!(skipped.code, "nearest_skipped_notes");
    assert_eq!(skipped.severity, crate::formula::FormulaSeverity::Info);
    assert!(
        skipped.message.contains("skipped 6 "),
        "{}",
        skipped.message
    );
    assert!(
        skipped
            .message
            .ends_with("B1.md, B2.md, B3.md, B4.md, B5.md")
    );
}

fn audit_view(dir: &tempfile::TempDir, id: &str) -> Result<crate::views::SavedViewResult> {
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(dir);
    index.sync(&vault).unwrap();
    index.reader().unwrap().run_saved_view(
        &vault,
        &crate::views::SavedViewRequest {
            id: id.into(),
            focused_note: None,
            cursor: None,
            page_size: 100,
            today: "2026-12-12".into(),
            view: None,
            overrides: None,
        },
    )
}

#[test]
fn a_view_where_reads_formula_fields_and_nearest() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "relation_a":{"type":"string","x-notes":{"kind":"link"}},
                  "base":{"type":"number"},
                  "double":{"type":"number","x-notes":{"formula":"property(\"base\") * 2"}}
                }}"#,
        ),
        (
            ".notes-app/predicates.json",
            r#"{"relation_a":{"transitive":true}}"#,
        ),
        (
            ".notes-app/views/formula.json",
            r#"{"id":"formula","name":"F","kind":"list","source":{"where":"property(\"double\") == 4"}}"#,
        ),
        (
            ".notes-app/views/near.json",
            r#"{"id":"near","name":"N","kind":"list","source":{"where":"nearest(\"relation_a\", \"base\") == 2"}}"#,
        ),
        ("Alpha.md", "---\nbase: 2\n---\n"),
        ("Bravo.md", "---\nrelation_a: \"[[Alpha]]\"\n---\n"),
    ]);
    let notes = |id: &str| {
        audit_view(&dir, id)
            .unwrap()
            .page
            .rows
            .into_iter()
            .map(|row| row.note)
            .collect::<Vec<_>>()
    };
    assert_eq!(notes("formula"), ["Alpha.md"]);
    assert_eq!(notes("near"), ["Bravo.md"]);
}

#[test]
fn a_view_where_that_hits_the_scan_limit_reports_it_instead_of_dropping_rows() {
    let mut engine = FormulaEngine::default();
    engine
        .insert("where", "count(structural_children where true) > 0")
        .unwrap();
    let mut data = FormulaData::default();
    data.collections.structural_children = vec![FormulaCandidate::default(); 10_001];
    let result = engine.evaluate("where", &data).unwrap();
    let error = view_source_verdict(&result, "Alpha.md")
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("10,000") && error.contains("10001") && error.contains("Alpha.md"),
        "{error}"
    );
}

#[test]
fn a_row_over_the_scan_limit_names_the_row_and_formula() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "size":{"type":"number","x-notes":{"formula":"count(structural_children where true)"}}
                }}"#,
        ),
        ("Alpha.md", "body\n"),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let file_id = reader
        .conn
        .query_row(
            "SELECT file_id FROM files WHERE path='Alpha.md'",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap();
    let mut data = FormulaData {
        entity_id: "Alpha.md".into(),
        ..FormulaData::default()
    };
    data.collections.structural_children = vec![FormulaCandidate::default(); 10_001];
    let results = reader
        .evaluate_formulas(&file_id, None, &["size".into()], &data)
        .unwrap();
    assert_eq!(results["size"].value, FormulaValue::Null);
    let message = &results["size"].diagnostics[0].message;
    assert!(
        message.contains("10001") && message.ends_with("(formula 'size' on 'Alpha.md')"),
        "{message}"
    );
}

#[test]
fn collection_filters_read_each_candidates_own_effective_values() {
    let count = |key: &str, filter: &str| {
        format!(
            r#""{key}":{{"type":"number","x-notes":{{"formula":"count(outgoing(\"relation_a\") where {filter})"}}}}"#
        )
    };
    let owner = format!(
        r#"{{"$id":"owner","x-notes":{{"match":[{{"folder":"one/**"}}]}},"properties":{{
              "relation_a":{{"type":"array","items":{{"type":"string","x-notes":{{"kind":"link"}}}}}},
              "double":{{"type":"number","x-notes":{{"formula":"property(\"base\") * 2"}}}},
              {},{},{},{},{},{},
              "parents":{{"type":"number","x-notes":{{"formula":"count(structural_children where structural_child_count > 0)"}}}}
            }}}}"#,
        count("other_formula", r#"property(\"double\") == 20"#),
        count("derived", r#"property(\"flag\") == \"on\""#),
        count("virtual", r#"not is_empty(property(\"inverse_a\"))"#),
        count("metric", "backlink_count > 0"),
        count(
            "nested",
            r#"count(outgoing(\"relation_a\") where property(\"base\") == 3) == 1"#
        ),
        count("loop", r#"property(\"loop\") > 0"#),
    );
    let target = format!(
        r#"{{"$id":"target","x-notes":{{"match":[{{"folder":"two/**"}}]}},"properties":{{
              "relation_a":{{"type":"array","items":{{"type":"string","x-notes":{{"kind":"link"}}}}}},
              "double":{{"type":"number","x-notes":{{"formula":"property(\"base\") * 10"}}}},
              {}
            }}}}"#,
        count("loop", r#"property(\"loop\") > 0"#),
    );
    let dir = audit_vault(&[
        (".notes-app/schemas/owner.schema.json", &owner),
        (".notes-app/schemas/target.schema.json", &target),
        (
            ".notes-app/predicates.json",
            r#"{"relation_a":{"inverse":"inverse_a"}}"#,
        ),
        (
            ".notes-app/rules/derive.toml",
            "[[derive]]\nid='flag'\nwhen='property(\"base\") == 2'\nset={flag='on'}\n",
        ),
        (
            "one/Alpha.md",
            "---\nrelation_a: [\"[[two/Bravo]]\"]\n---\n\n## Heading\n\ntext\n",
        ),
        (
            "two/Bravo.md",
            "---\nbase: 2\nrelation_a: [\"[[two/Charlie]]\"]\n---\n[[two/Charlie]]\n",
        ),
        (
            "two/Charlie.md",
            "---\nbase: 3\nrelation_a: [\"[[two/Bravo]]\"]\n---\n[[two/Bravo]]\n",
        ),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let page = audit_query(
        &dir,
        &vault,
        &[
            "other_formula",
            "derived",
            "virtual",
            "metric",
            "nested",
            "parents",
            "loop",
        ],
    );
    let alpha = audit_row(&page, "one/Alpha.md");
    for key in [
        "other_formula",
        "derived",
        "virtual",
        "metric",
        "nested",
        "parents",
    ] {
        assert_eq!(
            alpha.formulas[key].value,
            FormulaValue::Number(1.0),
            "{key}: {:?}",
            alpha.formulas[key].diagnostics
        );
    }
    // Bravo and Charlie roll each other up, so the cell is null and says why.
    let cycle = &alpha.formulas["loop"];
    assert_eq!(cycle.value, FormulaValue::Null);
    assert_eq!(cycle.diagnostics[0].code, "formula_cycle");
}

#[test]
fn candidate_rollups_stop_at_the_depth_limit_and_in_dense_cycles() {
    let schema = r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
          "relation_a":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}},
          "sum":{"type":"number","x-notes":{"formula":"count(outgoing(\"relation_a\") where property(\"sum\") >= 0)"}}
        }}"#;
    let note = |targets: &[String]| format!("---\nrelation_a: [{}]\n---\n", targets.join(", "));
    let mut files = vec![
        (
            ".notes-app/schemas/fixture.schema.json".to_string(),
            schema.to_string(),
        ),
        (
            ".notes-app/predicates.json".to_string(),
            r#"{"relation_a":{}}"#.to_string(),
        ),
    ];
    // A chain longer than the depth limit, and notes that all link to each other.
    for at in 0..30 {
        let next: Vec<String> = (at < 29)
            .then(|| format!("\"[[chain{:02}]]\"", at + 1))
            .into_iter()
            .collect();
        files.push((format!("chain{at:02}.md"), note(&next)));
    }
    for at in 0..12 {
        let others: Vec<String> = (0..12)
            .filter(|other| *other != at)
            .map(|other| format!("\"[[dense{other:02}]]\""))
            .collect();
        files.push((format!("dense{at:02}.md"), note(&others)));
    }
    let files = files
        .iter()
        .map(|(path, body)| (path.as_str(), body.as_str()))
        .collect::<Vec<_>>();
    let dir = audit_vault(&files);
    let vault = Vault::open(dir.path()).unwrap();
    let page = audit_query(&dir, &vault, &["sum"]);
    let cell = |note: &str| &audit_row(&page, note).formulas["sum"];
    assert_eq!(cell("chain29.md").value, FormulaValue::Number(0.0));
    assert_eq!(cell("chain20.md").value, FormulaValue::Number(1.0));
    assert_eq!(cell("chain00.md").value, FormulaValue::Null);
    assert_eq!(cell("chain00.md").diagnostics[0].code, "formula_depth");
    assert_eq!(cell("dense00.md").value, FormulaValue::Null);
    assert_eq!(cell("dense00.md").diagnostics[0].code, "formula_cycle");
}

#[test]
fn info_diagnostics_neither_warn_nor_stop_rules_and_derivations() {
    let dir = audit_vault(&[
        (
            ".notes-app/rules/rules.toml",
            "[[style]]\nid='idle'\nwhen='coalesce(task_progress, 0) == 0'\ntarget='block'\nset={accent='red'}\n\n\
                 [[derive]]\nid='done'\nwhen='task_progress == 1'\nset={state='done'}\n",
        ),
        ("Alpha.md", "No tasks.\n"),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let page = audit_query(&dir, &vault, &[]);
    let row = audit_row(&page, "Alpha.md");
    let rules = row.rules.as_ref().unwrap();
    assert!(rules.diagnostics.is_empty(), "{:?}", rules.diagnostics);
    assert_eq!(rules.styles.len(), 1);
    assert!(
        !row.properties
            .iter()
            .any(|property| property.key == "state"),
        "{:?}",
        row.properties
    );
}

#[test]
fn rules_and_derivations_know_inverse_and_mirror_keys() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "relation_a":{"type":"string","x-notes":{"kind":"link"}},
                  "relation_b":{"type":"string","x-notes":{"kind":"link","mirror":"mirror_b"}}
                }}"#,
        ),
        (
            ".notes-app/predicates.json",
            r#"{"relation_a":{"inverse":"inverse_a"},"relation_c":{"inverse":"inverse_c"}}"#,
        ),
        (
            ".notes-app/rules/rules.toml",
            "[[style]]\nid='held'\nwhen='not is_empty(property(\"inverse_a\")) or not is_empty(property(\"inverse_c\"))'\ntarget='block'\nset={accent='red'}\n\n\
                 [[derive]]\nid='mirrored'\nwhen='not is_empty(property(\"mirror_b\")) or not is_empty(property(\"inverse_c\"))'\nset={state='held'}\n",
        ),
        ("Alpha.md", "Alpha.\n"),
        (
            "Bravo.md",
            "---\nrelation_a: \"[[Alpha]]\"\nrelation_b: \"[[Alpha]]\"\n---\n",
        ),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let page = audit_query(&dir, &vault, &[]);
    let row = audit_row(&page, "Alpha.md");
    let rules = row.rules.as_ref().unwrap();
    assert!(rules.diagnostics.is_empty(), "{:?}", rules.diagnostics);
    assert_eq!(rules.styles.len(), 1);
    assert!(
        row.properties
            .iter()
            .any(|property| property.key == "state" && property.value.is_some()),
        "{:?}",
        row.properties
    );
}

#[test]
fn column_overrides_apply_to_a_saved_view_and_keep_its_own_fields_as_defaults() {
    let dir = audit_vault(&[
        (
            ".notes-app/views/kept.json",
            r#"{"id":"kept","name":"K","kind":"table","source":{"where":"property(\"rank\") == 1"},"fields":["rank"]}"#,
        ),
        ("Alpha.md", "---\nrank: 1\n---\n"),
        ("Bravo.md", "---\nrank: 2\n---\n"),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let name = crate::views::SavedViewField::File {
        file: crate::views::IntrinsicFileField::Name,
    };
    let result = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "kept".into(),
                focused_note: None,
                cursor: None,
                page_size: 10,
                today: "2026-12-13".into(),
                view: None,
                overrides: Some(crate::views::SavedViewOverrides {
                    fields: vec![name.clone()],
                    sort: Vec::new(),
                }),
            },
        )
        .unwrap();
    assert_eq!(result.fields, [name]);
    assert_eq!(
        result.default_fields,
        [crate::views::SavedViewField::Property("rank".into())]
    );
    assert_eq!(result.page.rows.len(), 1);
}

#[test]
fn saved_view_rows_with_equal_values_are_ordered_by_name_then_path() {
    let note = "---\nrank: 1\n---\n";
    let dir = audit_vault(&[
        (
            ".notes-app/views/kept.json",
            r#"{"id":"kept","name":"K","kind":"table","source":{"where":"property(\"rank\") == 1"},"fields":["rank"],"sort":[{"field":"rank","dir":"desc"}]}"#,
        ),
        ("golf.md", note),
        ("Echo.md", note),
        ("B/Delta.md", note),
        ("A/Delta.md", note),
        ("Foxtrot.md", note),
        ("Z/Alpha.md", note),
        ("Charlie.md", note),
        ("Bravo.md", note),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    // Read in two pages, so the order also holds across the cursor.
    let mut notes = Vec::new();
    let mut cursor = None;
    loop {
        let result = index
            .reader()
            .unwrap()
            .run_saved_view(
                &vault,
                &crate::views::SavedViewRequest {
                    id: "kept".into(),
                    focused_note: None,
                    cursor,
                    page_size: 3,
                    today: "2026-12-13".into(),
                    view: None,
                    overrides: None,
                },
            )
            .unwrap();
        notes.extend(result.page.rows.into_iter().map(|row| row.note));
        cursor = result.page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(
        notes,
        [
            "Z/Alpha.md",
            "Bravo.md",
            "Charlie.md",
            "A/Delta.md",
            "B/Delta.md",
            "Echo.md",
            "Foxtrot.md",
            "golf.md",
        ]
    );
}

#[test]
fn in_degree_counts_written_edges_and_not_their_inverse_projection() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "relation_a":{"type":"string","x-notes":{"kind":"link"}},
                  "relation_b":{"type":"string","x-notes":{"kind":"link"}},
                  "represents":{"type":"string","x-notes":{"kind":"link"}},
                  "degree":{"type":"number","x-notes":{"formula":"in_degree_distinct"}}
                }}"#,
        ),
        (
            ".notes-app/predicates.json",
            r#"{"relation_a":{"inverse":"inverse_a"},"relation_b":{"symmetric":true},"represents":{"promote":[{"heading":"Group"}]}}"#,
        ),
        (
            "Alpha.md",
            "---\nrelation_a: \"[[Echo]]\"\nrepresents: \"[[Bravo]]\"\n---\n\n# Group\n\n[[Bravo]].\n",
        ),
        ("Bravo.md", "Bravo.\n"),
        ("Charlie.md", "---\nrelation_b: \"[[Delta]]\"\n---\n"),
        ("Delta.md", "Delta.\n"),
        ("Echo.md", "Echo.\n"),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let expected: HashMap<String, i64> = {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT target_path,COUNT(*) FROM (
                       SELECT DISTINCT predicate,source_path,target_path
                         FROM relation_edge_facets
                        WHERE target_path IS NOT NULL
                          AND source_path<>target_path
                          AND origin IN ('authored','promoted')
                     ) GROUP BY target_path",
            )
            .unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<HashMap<_, _>>>()
            .unwrap()
    };
    let page = index
        .reader()
        .unwrap()
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec!["degree".into()],
                cursor: None,
                page_size: 100,
                today: "2026-12-12".into(),
                note: None,
            },
        )
        .unwrap();
    assert_eq!(expected.get("Bravo.md"), Some(&1));
    for row in &page.rows {
        assert_eq!(
            row.formulas["degree"].value,
            FormulaValue::Number(expected.get(&row.note).copied().unwrap_or(0) as f64),
            "in_degree_distinct oracle for {}",
            row.note
        );
    }
    assert_eq!(
        audit_row(&page, "Bravo.md").formulas["degree"].value,
        FormulaValue::Number(1.0),
        "an authored and promoted represents edge is one stored edge"
    );
}

#[test]
fn a_derivation_on_a_mirrored_key_keeps_the_mirror_instead_of_conflicting() {
    let dir = audit_vault(&[
        (
            ".notes-app/predicates.json",
            r#"{"relation_a":{"inverse":"inverse_a"}}"#,
        ),
        (
            ".notes-app/rules/rules.toml",
            "[[derive]]\nid='one'\nwhen='true'\nset={inverse_a='by_rule'}\n",
        ),
        ("Alpha.md", "Alpha.\n"),
        ("Bravo.md", "---\nrelation_a: \"[[Alpha]]\"\n---\n"),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let page = audit_query(&dir, &vault, &[]);
    let property = audit_row(&page, "Alpha.md")
        .properties
        .iter()
        .find(|property| property.key == "inverse_a")
        .unwrap();
    assert!(!property.conflicted, "{:?}", property.diagnostics);
    assert_eq!(property.value, Some(serde_json::json!(["[[Bravo]]"])));
}
#[test]
fn validation_reports_duplicate_schema_ids() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/one.schema.json",
            r#"{"$id":"shared","x-notes":{"match":[{"folder":"**"}]}}"#,
        ),
        (
            ".notes-app/schemas/two.schema.json",
            r#"{"$id":"shared","x-notes":{"match":[{"folder":"other/**"}]}}"#,
        ),
    ]);

    let report = super::validate_vault(&Vault::open(dir.path()).unwrap()).unwrap();
    let duplicates = report
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "duplicate_schema_id")
        .collect::<Vec<_>>();
    assert_eq!(duplicates.len(), 1, "{:?}", report.diagnostics);
    assert_eq!(duplicates[0].path, ".notes-app/schemas");
    assert_eq!(duplicates[0].severity, Some(DiagnosticSeverity::Error));
    assert_eq!(duplicates[0].key.as_deref(), Some("shared"));
}

#[test]
fn validation_reports_invalid_declarations_and_predicate_graph_limits() {
    let invalid = audit_vault(&[
        (".notes-app/schemas/broken.schema.json", "{"),
        (".notes-app/predicates.json", "not JSON"),
        ("Alpha.md", "A neutral entry.\n"),
    ]);
    let report = super::validate_vault(&Vault::open(invalid.path()).unwrap()).unwrap();
    for code in ["invalid_schema", "predicates_invalid_json"] {
        assert!(
            report
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == code),
            "missing {code}: {:?}",
            report.diagnostics
        );
    }

    let graph = audit_vault(&[
        (
            ".notes-app/schemas/entry.schema.json",
            r#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{"relation_a":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}}}}"#,
        ),
        (
            ".notes-app/predicates.json",
            r#"{"relation_a":{"acyclic":true,"transitive":true,"max_depth":99}}"#,
        ),
        ("Alpha.md", "---\nrelation_a: [\"[[Bravo]]\"]\n---\n"),
        ("Bravo.md", "---\nrelation_a: [\"[[Alpha]]\"]\n---\n"),
    ]);
    let report = super::validate_vault(&Vault::open(graph.path()).unwrap()).unwrap();
    for code in ["predicate_depth_capped", "relation_cycle"] {
        assert!(
            report
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == code),
            "missing {code}: {:?}",
            report.diagnostics
        );
    }
}

#[test]
fn validation_reports_missing_unreadable_and_evicted_notes_without_treating_them_as_empty() {
    let dir = audit_vault(&[
        ("Alpha.md", "A neutral entry.\n"),
        ("Bravo.md", "Another entry.\n"),
        ("Charlie.md", "A third entry.\n"),
    ]);
    let mut vault = Vault::open(dir.path()).unwrap();
    vault.mark_unavailable_for_test("Bravo.md");
    fs::remove_file(dir.path().join("Alpha.md")).unwrap();
    fs::remove_file(dir.path().join("Bravo.md")).unwrap();
    fs::remove_file(dir.path().join("Charlie.md")).unwrap();
    fs::create_dir(dir.path().join("Charlie.md")).unwrap();

    let report = super::validate_vault(&vault).unwrap();
    assert!(
        report.diagnostics.iter().any(|diagnostic| {
            diagnostic.path == "Alpha.md" && diagnostic.code == "unreadable_file"
        }),
        "missing file diagnostic: {:?}",
        report.diagnostics
    );
    assert!(
        report.diagnostics.iter().any(|diagnostic| {
            diagnostic.path == "Bravo.md" && diagnostic.code == "file_unavailable"
        }),
        "evicted file diagnostic: {:?}",
        report.diagnostics
    );
    assert!(
        report.diagnostics.iter().any(|diagnostic| {
            diagnostic.path == "Charlie.md" && diagnostic.code == "unreadable_file"
        }),
        "unreadable file diagnostic: {:?}",
        report.diagnostics
    );
}

#[test]
fn validation_handles_empty_input_and_preserves_bom_crlf_and_unicode_concurrently() {
    let empty = audit_vault(&[("Empty.md", "")]);
    let report = super::validate_vault(&Vault::open(empty.path()).unwrap()).unwrap();
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);

    let dir = audit_vault(&[(
        "資料/Δelta.md",
        "\u{feff}A neutral note with café and 🌱.\r\n",
    )]);
    let path = dir.path().join("資料/Δelta.md");
    let before = fs::read(&path).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| super::validate_vault(&vault));
        let right = scope.spawn(|| super::validate_vault(&vault));
        (
            left.join().unwrap().unwrap(),
            right.join().unwrap().unwrap(),
        )
    });
    assert_eq!(left, right);
    assert!(left.diagnostics.is_empty(), "{:?}", left.diagnostics);
    assert_eq!(fs::read(path).unwrap(), before);
    assert!(!dir.path().join(".notes-app").exists());
}

#[test]
fn validation_checks_bom_crlf_frontmatter_and_unicode_schema_length_limits() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/entry.schema.json",
            r#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"required":["field_label"],"properties":{"field_label":{"type":"string","maxLength":2}}}"#,
        ),
        (
            "資料/Delta.md",
            "\u{feff}---\r\nfield_label: \"é🌱\"\r\n---\r\nA neutral entry.\r\n",
        ),
        (
            "Zeta.md",
            "\u{feff}---\r\nfield_label: \"é🌱x\"\r\n---\r\nAnother entry.\r\n",
        ),
    ]);

    let report = super::validate_vault(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(
        report.diagnostics.len(),
        1,
        "unexpected validation diagnostics: {:?}",
        report.diagnostics
    );
    assert_eq!(report.diagnostics[0].path, "Zeta.md");
    assert_eq!(report.diagnostics[0].code, "property_length");
    assert_eq!(report.diagnostics[0].key.as_deref(), Some("field_label"));
}

#[test]
fn validation_accepts_a_vault_with_no_notes_or_declarations() {
    let dir = audit_vault(&[]);
    let report = super::validate_vault(&Vault::open(dir.path()).unwrap()).unwrap();
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    assert!(!dir.path().join(".notes-app").exists());
}

#[test]
fn merge_type_mismatch_does_not_expose_seed_default_across_oracles() {
    let vault_dir = tempfile::tempdir().unwrap();
    let schemas = vault_dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
            schemas.join("fixture.schema.json"),
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{"entry":{"type":"array","default":["fallback"],"x-notes":{"merge":"union"}}}}"#,
        )
        .unwrap();
    fs::write(
        vault_dir.path().join("Alpha.md"),
        "## Heading\nentry:: invalid\n",
    )
    .unwrap();

    let vault = Vault::open(vault_dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    index.sync(&vault).unwrap();
    let heading_id = index
        .reader()
        .unwrap()
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id;

    for table in ["effective_properties", "cache_effective_properties"] {
        let sql = format!("SELECT value_json FROM {table} WHERE scope_id=?1 AND key='entry'");
        let value: Option<String> = index
            .conn
            .query_row(&sql, [&heading_id], |row| row.get(0))
            .optional()
            .unwrap()
            .flatten();
        assert_eq!(value, None, "{table} has no contributing scope");
    }
    let entry = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap()
        .into_iter()
        .find(|property| property.key == "entry")
        .unwrap();
    assert!(
        entry.value.is_none(),
        "ignored values do not activate defaults"
    );
    assert!(entry.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "merge_value_type"
            && diagnostic.severity == Some(DiagnosticSeverity::Info)
            && diagnostic.message.contains("entry")
            && diagnostic.message.contains(&heading_id)
    }));
}

#[test]
fn a_sibling_scope_does_not_change_the_effective_key_spelling() {
    let vault_dir = tempfile::tempdir().unwrap();
    fs::write(
        vault_dir.path().join("Alpha.md"),
        "## One\nField_entry:: 1\n## Two\nfield_entry:: 2\n",
    )
    .unwrap();
    let vault = Vault::open(vault_dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    index.sync(&vault).unwrap();
    let heading_id = index
        .reader()
        .unwrap()
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Two"))
        .unwrap()
        .block
        .block_id;

    for table in ["effective_properties", "cache_effective_properties"] {
        let sql = format!("SELECT key FROM {table} WHERE scope_id=?1");
        let key: String = index
            .conn
            .query_row(&sql, [&heading_id], |row| row.get(0))
            .unwrap();
        assert_eq!(key, "field_entry", "{table}");
    }
    let properties = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap();
    assert_eq!(properties[0].key, "field_entry");
}

#[test]
fn conflicted_or_misstored_unset_does_not_stop_a_combining_merge() {
    let vault_dir = tempfile::tempdir().unwrap();
    let schemas = vault_dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
        schemas.join("fixture.schema.json"),
        r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
              "field_duplicate_unset":{"type":"array","x-notes":{"merge":"union"}},
              "field_store_unset_union":{"type":"array","x-notes":{"merge":"union","storage":"app"}}
            }}"#,
    )
    .unwrap();
    fs::write(
            vault_dir.path().join("Alpha.md"),
            "---\nfield_duplicate_unset: [Alpha]\n---\n## Heading\nfield_duplicate_unset:: !unset\nfield_duplicate_unset:: [Beta]\nfield_store_unset_union:: !unset\n",
        )
        .unwrap();

    let vault = Vault::open(vault_dir.path()).unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(vault_dir.path(), &local.path().join("device.json")).unwrap();
    let note_id = catalog.ensure_note_identity("Alpha.md").unwrap();
    catalog
        .set_app_property(
            &note_id,
            "field_store_unset_union",
            serde_json::json!(["Root"]),
            &[],
        )
        .unwrap();

    let (_index_dir, mut index) = index_for(&vault_dir);
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let heading_id = index
        .reader()
        .unwrap()
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id;

    let sql_values = |table: &str| {
        let sql = format!("SELECT key,value_json,has_conflict FROM {table} WHERE scope_id=?1");
        let mut stmt = index.conn.prepare(&sql).unwrap();
        stmt.query_map([&heading_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })
        .unwrap()
        .map(|row| {
            let (key, value, conflicted) = row.unwrap();
            let value = value.and_then(|value| serde_json::from_str(&value).ok());
            (key, (value, conflicted))
        })
        .collect::<BTreeMap<_, _>>()
    };
    let expected = BTreeMap::from([
        (
            "field_duplicate_unset".into(),
            (Some(serde_json::json!(["Alpha"])), false),
        ),
        (
            "field_store_unset_union".into(),
            (Some(serde_json::json!(["Root"])), false),
        ),
    ]);
    assert_eq!(sql_values("effective_properties"), expected);
    assert_eq!(sql_values("cache_effective_properties"), expected);
    let rust_values = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap()
        .into_iter()
        .map(|property| (property.key, (property.value, property.conflicted)))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(rust_values, expected);

    let resolved = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap();
    assert!(
        resolved
            .iter()
            .find(|property| property.key == "field_duplicate_unset")
            .unwrap()
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "property_conflict")
    );
    assert!(
        resolved
            .iter()
            .find(|property| property.key == "field_store_unset_union")
            .unwrap()
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "storage_conflict")
    );
}

#[test]
fn case_insensitive_date_merge_matches_views_cache_and_resolver() {
    let vault_dir = tempfile::tempdir().unwrap();
    let schemas = vault_dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
            schemas.join("fixture.schema.json"),
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{"entry":{"type":"string","format":"date","x-notes":{"merge":"min"}}}}"#,
        )
        .unwrap();
    fs::write(
        vault_dir.path().join("Alpha.md"),
        "---\nentry: 2024-02-01\n---\n## Heading\nENTRY:: 2024-01-01\n",
    )
    .unwrap();

    let vault = Vault::open(vault_dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    index.sync(&vault).unwrap();
    let heading_id = index
        .reader()
        .unwrap()
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id;

    let sql_value = |table: &str| {
        index
            .conn
            .query_row(
                &format!("SELECT value_text FROM {table} WHERE scope_id=?1 AND key='entry'"),
                [&heading_id],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
    };
    assert_eq!(sql_value("effective_properties"), "2024-01-01");
    assert_eq!(sql_value("cache_effective_properties"), "2024-01-01");
    assert_eq!(
        index
            .reader()
            .unwrap()
            .effective_properties(&heading_id)
            .unwrap()
            .into_iter()
            .find(|property| property.key.eq_ignore_ascii_case("entry"))
            .and_then(|property| property.value),
        Some(Value::String("2024-01-01".into()))
    );
}

#[test]
fn datetime_min_merge_uses_epoch_millisecond_tie_order_across_oracles() {
    let vault_dir = tempfile::tempdir().unwrap();
    let schemas = vault_dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
            schemas.join("fixture.schema.json"),
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{"entry":{"type":"string","format":"date-time","x-notes":{"merge":"min"}}}}"#,
        )
        .unwrap();
    fs::write(
            vault_dir.path().join("Alpha.md"),
            "---\nentry: \"2024-01-01T00:00:00.000100Z\"\n---\n## Heading\nentry:: \"2024-01-01T00:00:00.000900Z\"\n",
        )
        .unwrap();

    let vault = Vault::open(vault_dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    index.sync(&vault).unwrap();
    let heading_id = index
        .reader()
        .unwrap()
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id;

    let mut stmt = index
        .conn
        .prepare("SELECT value_num FROM properties WHERE key='entry' ORDER BY value_num")
        .unwrap();
    let millisecond_values = stmt
        .query_map([], |row| row.get::<_, f64>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(millisecond_values.len(), 2);
    assert_eq!(millisecond_values[0], millisecond_values[1]);

    for table in ["effective_properties", "cache_effective_properties"] {
        let value: String = index
            .conn
            .query_row(
                &format!("SELECT value_text FROM {table} WHERE scope_id=?1 AND key='entry'"),
                [&heading_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value, "2024-01-01T00:00:00.000900Z", "{table}");
    }
    assert_eq!(
        index
            .reader()
            .unwrap()
            .effective_properties(&heading_id)
            .unwrap()
            .into_iter()
            .find(|property| property.key == "entry")
            .and_then(|property| property.value),
        Some(Value::String("2024-01-01T00:00:00.000900Z".into()))
    );
}

#[test]
fn effective_property_scope_limit_does_not_return_a_partial_merge() {
    let vault_dir = tempfile::tempdir().unwrap();
    let schemas = vault_dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
            schemas.join("fixture.schema.json"),
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{"entry":{"type":"array","default":["fallback"],"x-notes":{"merge":"union"}}}}"#,
        )
        .unwrap();
    fs::write(vault_dir.path().join("Alpha.md"), "## Heading\n").unwrap();

    let vault = Vault::open(vault_dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    index.sync(&vault).unwrap();
    let heading_id = index
        .reader()
        .unwrap()
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id;
    let file_id: String = index
        .conn
        .query_row(
            "SELECT file_id FROM files WHERE path='Alpha.md'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let max_ordinal: i64 = index
        .conn
        .query_row(
            "SELECT COALESCE(MAX(ordinal),-1) FROM blocks WHERE file_id=?1",
            [&file_id],
            |row| row.get(0),
        )
        .unwrap();

    for depth in (1..=128).rev() {
        let block_id = format!("scope-{depth}");
        let parent_id = (depth < 128).then(|| format!("scope-{}", depth + 1));
        index
            .conn
            .execute(
                "INSERT INTO blocks(block_id,file_id,parent_id,ordinal,kind,task_status,
                       line_start,line_end,byte_start,byte_end,authored_anchor,anchor_status,heading_path)
                     VALUES(?1,?2,?3,?4,'paragraph',NULL,1,1,0,0,NULL,NULL,NULL)",
                params![block_id, file_id, parent_id, max_ordinal + 130 - depth],
            )
            .unwrap();
    }
    index
        .conn
        .execute(
            "UPDATE blocks SET parent_id='scope-1' WHERE block_id=?1",
            [&heading_id],
        )
        .unwrap();
    index
        .conn
        .execute(
            "INSERT INTO properties(file_id,scope_id,key,origin,value_type,value_text,
                   value_num,value_json,byte_start,byte_end,conflict)
                 VALUES(?1,'scope-128','entry','line','list',NULL,NULL,'[\"far\"]',NULL,NULL,0)",
            [&file_id],
        )
        .unwrap();
    let tx = index.conn.transaction().unwrap();
    delete_query_caches_for_file(&tx, &file_id).unwrap();
    refresh_note_query_caches(
        &tx,
        &file_id,
        &Analysis::default(),
        std::slice::from_ref(&heading_id),
    )
    .unwrap();
    tx.commit().unwrap();

    let resolved = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap();
    assert!(
        resolved.iter().any(|property| property.key == "entry"),
        "Rust resolver omitted the boundary property: {resolved:?}"
    );
    for table in ["effective_properties", "cache_effective_properties"] {
        let sql = format!(
            "SELECT value_json,limit_exceeded,source_scope_id,origin,depth
                   FROM {table}
                  WHERE scope_id=?1 AND key='entry'"
        );
        let row = index
            .conn
            .query_row(&sql, [&heading_id], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, bool>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, u32>(4)?,
                ))
            })
            .optional()
            .unwrap();
        let Some((value, limit_exceeded, source, origin, depth)) = row else {
            panic!("{table} omitted the depth-limited property row");
        };
        assert!(value.is_none(), "{table} must not expose a partial union");
        assert!(limit_exceeded, "{table} must report the ancestry limit");
        assert_eq!(source.as_deref(), Some("scope-128"), "{table} source");
        assert_eq!(origin, "line", "{table} origin");
        assert_eq!(depth, 128, "{table} depth");
    }
    let entry = resolved
        .into_iter()
        .find(|property| property.key == "entry")
        .expect("Rust resolver must keep the depth-limited property row");
    assert!(entry.value.is_none());
    assert!(!entry.conflicted);
    assert_eq!(entry.source_block_id.as_deref(), Some("scope-128"));
    assert_eq!(entry.origin, PropertyOrigin::Line);
    assert_eq!(entry.inheritance_depth, 128);
    assert!(entry.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "scope_depth_limit"
            && diagnostic.severity == Some(DiagnosticSeverity::Info)
            && diagnostic.message.contains("128")
    }));
}

#[test]
fn invalid_schema_and_empty_scopes_keep_effective_properties_consistent() {
    let vault_dir = tempfile::tempdir().unwrap();
    let schemas = vault_dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
            schemas.join("fixture.schema.json"),
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{"entry":{"type":"array","x-notes":{"merge":"union"}}}"#,
        )
        .unwrap();
    fs::write(
        vault_dir.path().join("Alpha.md"),
        "---\nentry: root\n---\n## Heading\nentry:: near\n",
    )
    .unwrap();
    fs::write(vault_dir.path().join("Blank.md"), "## Heading\nitem\n").unwrap();

    let vault = Vault::open(vault_dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    index.sync(&vault).unwrap();
    assert!(
        SchemaRegistry::load(vault_dir.path())
            .unwrap()
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "invalid_schema")
    );

    let target_id = |path: &str| {
        index
            .reader()
            .unwrap()
            .blocks(path)
            .unwrap()
            .blocks
            .into_iter()
            .find(|block| block.heading_path.as_deref() == Some("Heading"))
            .unwrap()
            .block
            .block_id
    };
    let sql_value = |table: &str, target: &str| {
        index
            .conn
            .query_row(
                &format!("SELECT value_text FROM {table} WHERE scope_id=?1 AND key='entry'"),
                [target],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .unwrap()
            .flatten()
    };

    let alpha = target_id("Alpha.md");
    assert_eq!(
        sql_value("effective_properties", &alpha).as_deref(),
        Some("near")
    );
    assert_eq!(
        sql_value("cache_effective_properties", &alpha).as_deref(),
        Some("near")
    );
    let resolved = index
        .reader()
        .unwrap()
        .effective_properties(&alpha)
        .unwrap();
    assert_eq!(
        resolved
            .iter()
            .find(|property| property.key == "entry")
            .and_then(|property| property.value.as_ref()),
        Some(&Value::String("near".into()))
    );

    let blank = target_id("Blank.md");
    assert_eq!(sql_value("effective_properties", &blank), None);
    assert_eq!(sql_value("cache_effective_properties", &blank), None);
    assert!(
        index
            .reader()
            .unwrap()
            .effective_properties(&blank)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn effective_merge_views_cache_and_resolver_match_d103() {
    // Seed defaults stay at resolver read time; catalog {"unset":true} clears the app value under D28.
    let vault_dir = tempfile::tempdir().unwrap();
    let schemas = vault_dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
            schemas.join("fixture.schema.json"),
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
              "field_override":{"type":"string"},
              "field_override_unset":{"type":"string"},
              "field_enum_unset":{"enum":["Alpha","Beta"]},
              "field_union":{"type":"array","x-notes":{"merge":"union"}},
              "field_text_union":{"type":"string","x-notes":{"merge":"union"}},
              "field_union_duplicates":{"type":"array","x-notes":{"merge":"union"}},
              "field_intersect":{"type":"array","x-notes":{"merge":"intersect"}},
              "field_empty_intersect":{"type":"array","x-notes":{"merge":"intersect"}},
              "field_null_intersect":{"type":"array","x-notes":{"merge":"intersect"}},
              "field_min":{"type":"number","x-notes":{"merge":"min"}},
              "field_min_ignored":{"type":"number","x-notes":{"merge":"min"}},
              "field_max":{"type":"number","x-notes":{"merge":"max"}},
              "field_inferred_min":{"x-notes":{"merge":"min"}},
              "field_inferred_max":{"x-notes":{"merge":"max"}},
              "field_inferred_date_min":{"x-notes":{"merge":"min"}},
              "field_inferred_date_max":{"x-notes":{"merge":"max"}},
              "field_inferred_datetime_min":{"x-notes":{"merge":"min"}},
              "field_inferred_datetime_max":{"x-notes":{"merge":"max"}},
              "field_inferred_temporal_min":{"x-notes":{"merge":"min"}},
              "field_date_min":{"type":"string","format":"date","x-notes":{"merge":"min"}},
              "field_datetime":{"type":"string","format":"date-time","x-notes":{"merge":"max"}},
              "field_datetime_min":{"type":"string","format":"date-time","x-notes":{"merge":"min"}},
              "field_datetime_max":{"type":"string","format":"date-time","x-notes":{"merge":"max"}},
              "field_datetime_lower_z_max":{"type":"string","format":"date-time","x-notes":{"merge":"max"}},
              "field_datetime_lower_t_max":{"type":"string","format":"date-time","x-notes":{"merge":"max"}},
              "field_unset":{"type":"array","x-notes":{"merge":"union"}},
              "field_unset_invalid_parent":{"type":"array","x-notes":{"merge":"union"}},
              "field_unset_parent":{"type":"array","x-notes":{"merge":"union"}},
              "field_unset_after_invalid":{"type":"array","x-notes":{"merge":"union"}},
              "field_app_unset":{"type":"array","x-notes":{"merge":"union","storage":"app"}},
              "field_app_literal_unset":{"type":"string","x-notes":{"storage":"app"}},
              "field_invalid":{"type":"array","x-notes":{"merge":"union"}},
              "field_duplicate":{"type":"array","x-notes":{"merge":"union"}},
              "field_store_union":{"type":"array","x-notes":{"merge":"union","storage":"app"}},
              "field_empty_fallback":{"type":"array","x-notes":{"merge":"union","storage":"app"}},
              "field_store_override":{"type":"string","x-notes":{"storage":"app"}}
            }}"#,
        )
        .unwrap();
    fs::write(
            vault_dir.path().join(".notes-app/predicates.json"),
            r#"{"promoted":{"promote":[{"where":"property(\"field_unset\") == \"!unset\""},{"where":"property(\"field_enum_unset\") == \"!unset\""},{"where":"property(\"field_app_unset\") == \"!unset\""}]}}"#,
        )
        .unwrap();
    fs::write(
            vault_dir.path().join("Alpha.md"),
            format!(
                "\u{feff}{}",
                "---\nfield_override: root\nfield_override_unset: root\nfield_enum_unset: Alpha\nfield_union: [Alpha, Shared, \"Café\", true, true, false, null, 1, 1]\nfield_text_union: [Alpha]\nfield_union_duplicates: [Alpha, Alpha]\nfield_intersect: [Alpha, Shared, true, true, false, null, 1, 1, 2]\nfield_empty_intersect: [Alpha]\nfield_null_intersect: [Alpha]\nfield_min: 3\nfield_max: 10\nfield_inferred_min: 3\nfield_inferred_max: 10\nfield_inferred_date_min: 2024-02-01\nfield_inferred_date_max: 2024-01-01\nfield_inferred_datetime_min: \"2024-01-01T00:30:00+01:00\"\nfield_inferred_datetime_max: \"2024-01-01T00:30:00+01:00\"\nfield_inferred_temporal_min: 2024-01-01\nfield_date_min: 2024-02-01\nfield_datetime: \"2024-01-02T00:00:00Z\"\nfield_unset: [Alpha]\nfield_unset_invalid_parent: invalid\nfield_unset_parent: \"!unset\"\nfield_invalid: [Alpha]\nfield_duplicate: [Alpha]\n---\n## Heading\nfield_override:: near\nfield_override_unset:: !unset\nfield_enum_unset:: !unset\nFIELD_UNION:: [Beta, Shared, \"雪\", false, true, 1, 1, null, 2]\nfield_text_union:: [Beta]\nfield_union_duplicates:: [Beta, Beta]\nfield_intersect:: [Shared, Beta, true, false, null, 1, 1, 3]\nfield_empty_intersect:: []\nfield_null_intersect:: null\nfield_unset_invalid_parent:: !unset\nfield_unset_parent:: [near]\nfield_min:: 8\nfield_max:: 2\nfield_inferred_min:: 8\nfield_inferred_max:: 2\nfield_inferred_date_min:: 2024-01-01\nfield_inferred_date_max:: 2024-02-01\nfield_inferred_datetime_min:: \"2023-12-31T23:45:00Z\"\nfield_inferred_datetime_max:: \"2023-12-31T23:45:00Z\"\nfield_inferred_temporal_min:: \"2024-01-02T00:00:00Z\"\nfield_date_min:: 2024-01-01suffix\nfield_datetime:: 42\nfield_unset:: !unset\nfield_invalid:: not_a_list\nfield_duplicate:: [Beta]\nfield_duplicate:: [Gamma]\nfield_store_union:: [wrong]\nfield_store_override:: wrong\n\n[[Target]]\n".replace('\n', "\r\n")
            ),
        )
        .unwrap();
    let alpha_path = vault_dir.path().join("Alpha.md");
    let alpha = fs::read_to_string(&alpha_path)
            .unwrap()
            .replace(
                "field_unset_parent: \"!unset\"\r\nfield_invalid:",
                "field_unset_parent: \"!unset\"\r\nfield_unset_after_invalid: \"!unset\"\r\nfield_invalid:",
            )
            .replace(
                "field_unset_parent:: [near]\r\nfield_min::",
                "field_unset_parent:: [near]\r\nfield_unset_after_invalid:: invalid\r\nfield_min::",
            )
            .replace(
                "field_duplicate: [Alpha]\r\n---",
                "field_duplicate: [Alpha]\r\nfield_empty_fallback: [far]\r\n---",
            )
            .replace(
                "field_min:: 8\r\nfield_max:: 2",
                "field_min:: 8\r\nfield_min_ignored:: [item]\r\nfield_max:: 2",
            );
    fs::write(alpha_path, alpha).unwrap();
    fs::write(
            vault_dir.path().join("Target.md"),
            "---\nfield_union: [root]\nfield_datetime_min: \"2024-01-01T00:30:00+01:00\"\nfield_datetime_max: \"2024-01-01T00:30:00+01:00\"\nfield_datetime_lower_z_max: \"2025-01-01T00:00:00z\"\nfield_datetime_lower_t_max: \"2025-01-01t00:00:00Z\"\n---\n## Offset\nfield_datetime_min:: \"2023-12-31T23:45:00Z\"\nfield_datetime_max:: \"2023-12-31T23:45:00Z\"\nfield_datetime_lower_z_max:: \"2024-12-31T23:30:00Z\"\nfield_datetime_lower_t_max:: \"2024-12-31T23:30:00Z\"\n",
        )
        .unwrap();

    let vault = Vault::open(vault_dir.path()).unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(vault_dir.path(), &local.path().join("device.json")).unwrap();
    let note_id = catalog.ensure_note_identity("Alpha.md").unwrap();
    catalog
        .set_app_property(
            &note_id,
            "field_store_union",
            serde_json::json!(["root"]),
            &[],
        )
        .unwrap();
    catalog
        .set_app_property(
            &note_id,
            "field_store_override",
            Value::String("root".into()),
            &[],
        )
        .unwrap();
    catalog
        .set_app_property(
            &note_id,
            "field_app_unset",
            serde_json::json!(["Alpha"]),
            &[],
        )
        .unwrap();
    catalog
        .set_app_property(
            &note_id,
            "field_app_literal_unset",
            Value::String("root".into()),
            &[],
        )
        .unwrap();
    catalog
        .set_app_property(
            &note_id,
            "field_empty_fallback",
            serde_json::json!(["root"]),
            &[],
        )
        .unwrap();

    let (_index_dir, mut index) = index_for(&vault_dir);
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let blocks = index.reader().unwrap().blocks("Alpha.md").unwrap();
    let heading_id = blocks
        .blocks
        .iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id
        .clone();
    let provisional_heading_id = heading_id.clone();
    catalog
        .set_app_property(
            &heading_id,
            "field_empty_fallback",
            Value::String("nearer".into()),
            &[],
        )
        .unwrap();
    catalog
        .set_app_property(
            &heading_id,
            "field_store_union",
            serde_json::json!(["near"]),
            &[],
        )
        .unwrap();
    catalog
        .set_app_property(
            &heading_id,
            "field_store_override",
            Value::String("near".into()),
            &[],
        )
        .unwrap();
    catalog
        .set_app_property(
            &heading_id,
            "field_app_unset",
            serde_json::json!({"unset":true}),
            &[],
        )
        .unwrap();
    catalog
        .set_app_property(
            &heading_id,
            "field_app_literal_unset",
            Value::String("!unset".into()),
            &[],
        )
        .unwrap();
    index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();
    let heading_id = index
        .reader()
        .unwrap()
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Heading"))
        .unwrap()
        .block
        .block_id;
    assert_ne!(heading_id, provisional_heading_id);

    let file_id: String = index
        .conn
        .query_row(
            "SELECT file_id FROM files WHERE path='Alpha.md'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    for (name, sql, index_name) in [
            (
                "blocks",
                "SELECT block_id,parent_id FROM blocks WHERE file_id=?1",
                "USING INDEX",
            ),
            (
                "empty-properties check",
                "SELECT EXISTS(SELECT 1 FROM properties WHERE file_id=?1)",
                "properties_by_file_id",
            ),
            (
                "properties",
                "SELECT NULLIF(scope_id,file_id),key,origin,value_type,value_text,value_num,value_json,
                        byte_start,byte_end,conflict
                   FROM properties WHERE file_id=?1 ORDER BY prop_id",
                "properties_by_file_id",
            ),
            (
                "field rules",
                "SELECT key,value_type,object_value,items_json,relation_cardinality,merge_mode,
                        storage,schema_id,default_json,placement,enum_json,minimum,maximum,
                        auto_link,canonicalize_aliases,widget,formula,mirror,disambiguate_json,relation
                   FROM field_rules WHERE file_id=?1",
                "PRIMARY KEY",
            ),
        ] {
            let mut stmt = index
                .conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap();
            let plan = stmt
                .query_map([&file_id], |row| row.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert!(
                plan.iter().any(|line| line.contains(index_name)),
                "{name} cache-input query lost its index: {plan:?}"
            );
            eprintln!("{name} cache-input query plan: {plan:?}");
        }

    fn normalize(value: Value) -> Value {
        match value {
            Value::Number(number) => Value::from(number.as_f64().unwrap()),
            Value::Array(mut items) => {
                items = items.into_iter().map(normalize).collect();
                items.sort_by_key(Value::to_string);
                Value::Array(items)
            }
            value => value,
        }
    }
    let sql_values = |table: &str| {
        let sql = format!(
            "SELECT key,value_type,value_text,value_num,value_json,has_conflict
                   FROM {table} WHERE scope_id=?1"
        );
        let mut stmt = index.conn.prepare(&sql).unwrap();
        stmt.query_map([&heading_id], |row| {
            let key = row.get::<_, String>(0)?;
            let value_type = row.get::<_, String>(1)?;
            let text = row.get::<_, Option<String>>(2)?;
            let number = row.get::<_, Option<f64>>(3)?;
            let json = row.get::<_, Option<String>>(4)?;
            let conflicted = row.get::<_, bool>(5)?;
            let value = if conflicted {
                None
            } else {
                match value_type.as_str() {
                    "number" => number.map(Value::from),
                    "boolean" => text
                        .as_deref()
                        .and_then(|value| value.parse::<bool>().ok())
                        .map(Value::Bool),
                    "list" | "link" | "enum" => json
                        .as_deref()
                        .and_then(|value| serde_json::from_str(value).ok())
                        .or_else(|| text.map(Value::String)),
                    _ => json
                        .as_deref()
                        .and_then(|value| serde_json::from_str(value).ok())
                        .or_else(|| text.map(Value::String)),
                }
            };
            Ok((key, value, conflicted))
        })
        .unwrap()
        .map(|row| row.unwrap())
        .map(|(key, value, conflicted)| (key, (value.map(normalize), conflicted)))
        .collect::<BTreeMap<_, _>>()
    };
    let rust_values = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap()
        .into_iter()
        .map(|property| {
            (
                property.key,
                (property.value.map(normalize), property.conflicted),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let sql_depths = |table: &str| {
        let sql = format!("SELECT key,depth FROM {table} WHERE scope_id=?1");
        let mut stmt = index.conn.prepare(&sql).unwrap();
        stmt.query_map([&heading_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
        })
        .unwrap()
        .map(|row| row.unwrap())
        .collect::<BTreeMap<_, _>>()
    };
    let rust_depths = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap()
        .into_iter()
        .map(|property| (property.key, property.inheritance_depth))
        .collect::<BTreeMap<_, _>>();
    let expected = BTreeMap::<String, (Option<Value>, bool)>::from([
        (
            "field_override".into(),
            (Some(Value::String("near".into())), false),
        ),
        ("field_override_unset".into(), (None, false)),
        ("field_enum_unset".into(), (None, false)),
        (
            "field_union".into(),
            (
                Some(serde_json::json!([
                    "Alpha", "Beta", "Café", "Shared", "雪", 1.0, 2.0, false, null, true
                ])),
                false,
            ),
        ),
        (
            "field_text_union".into(),
            (Some(serde_json::json!(["Alpha", "Beta"])), false),
        ),
        (
            "field_union_duplicates".into(),
            (Some(serde_json::json!(["Alpha", "Beta"])), false),
        ),
        (
            "field_intersect".into(),
            (
                Some(serde_json::json!(["Shared", 1.0, false, null, true])),
                false,
            ),
        ),
        (
            "field_empty_intersect".into(),
            (Some(serde_json::json!([])), false),
        ),
        (
            "field_null_intersect".into(),
            (Some(serde_json::json!(["Alpha"])), false),
        ),
        ("field_min".into(), (Some(Value::from(3.0)), false)),
        ("field_min_ignored".into(), (None, true)),
        ("field_max".into(), (Some(Value::from(10.0)), false)),
        ("field_inferred_min".into(), (Some(Value::from(3.0)), false)),
        (
            "field_inferred_max".into(),
            (Some(Value::from(10.0)), false),
        ),
        (
            "field_inferred_date_min".into(),
            (Some(Value::String("2024-01-01".into())), false),
        ),
        (
            "field_inferred_date_max".into(),
            (Some(Value::String("2024-02-01".into())), false),
        ),
        (
            "field_inferred_datetime_min".into(),
            (
                Some(Value::String("2024-01-01T00:30:00+01:00".into())),
                false,
            ),
        ),
        (
            "field_inferred_datetime_max".into(),
            (Some(Value::String("2023-12-31T23:45:00Z".into())), false),
        ),
        (
            "field_inferred_temporal_min".into(),
            (Some(Value::String("2024-01-01".into())), false),
        ),
        ("field_date_min".into(), (None, true)),
        ("field_datetime".into(), (None, true)),
        ("field_unset".into(), (None, false)),
        ("field_unset_invalid_parent".into(), (None, false)),
        (
            "field_unset_parent".into(),
            (Some(serde_json::json!(["near"])), false),
        ),
        ("field_unset_after_invalid".into(), (None, true)),
        ("field_app_unset".into(), (None, false)),
        (
            "field_app_literal_unset".into(),
            (Some(Value::String("!unset".into())), false),
        ),
        ("field_invalid".into(), (None, true)),
        (
            "field_duplicate".into(),
            (Some(serde_json::json!(["Alpha"])), false),
        ),
        (
            "field_store_union".into(),
            (Some(serde_json::json!(["root"])), false),
        ),
        ("field_empty_fallback".into(), (None, true)),
        ("field_store_override".into(), (None, true)),
    ]);
    let union_scope_count: i64 = index
        .conn
        .query_row(
            "SELECT COUNT(*) FROM scope_property_states
                  WHERE scope_id=?1 AND key='field_union'",
            [&heading_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        union_scope_count, 2,
        "case variants share one key across scopes"
    );
    let (stored_date, date_type_fits): (String, bool) = index
        .conn
        .query_row(
            "SELECT value_text,type_fits FROM scope_property_states
                  WHERE scope_id=?1 AND key='field_date_min' AND source_scope_id=?1",
            [&heading_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored_date, "2024-01-01suffix");
    assert!(
        !date_type_fits,
        "a date suffix cannot fit the declared date type"
    );
    let view_values = sql_values("effective_properties");
    let cache_values = sql_values("cache_effective_properties");
    assert_eq!(view_values, expected, "Appendix A view");
    assert_eq!(cache_values, expected, "effective-property cache");
    assert_eq!(rust_values, expected, "Rust resolver");
    for table in ["effective_properties", "cache_effective_properties"] {
        let value_json: Option<String> = index
            .conn
            .query_row(
                &format!(
                    "SELECT value_json FROM {table} WHERE scope_id=?1 AND key='field_min_ignored'"
                ),
                [&heading_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value_json, None, "{table} omits a rejected merge value");
    }
    let sql_provenance = |table: &str, key: &str| {
        index
            .conn
            .query_row(
                &format!(
                    "SELECT source_scope_id,origin,depth,has_conflict
                           FROM {table} WHERE scope_id=?1 AND key=?2"
                ),
                [&heading_id, key],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, u32>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                },
            )
            .unwrap()
    };
    let expected_fallback = (Some(heading_id.clone()), "catalog".to_string(), 0, true);
    let view_fallback = sql_provenance("effective_properties", "field_empty_fallback");
    let cache_fallback = sql_provenance("cache_effective_properties", "field_empty_fallback");
    assert_eq!(
        view_fallback, cache_fallback,
        "Appendix A chooses the conflicted scope for an empty merge"
    );
    assert_eq!(
        view_fallback, expected_fallback,
        "a wrong-typed value is reported over a conflicted scope, which adds nothing"
    );
    let fallback = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap()
        .into_iter()
        .find(|property| property.key == "field_empty_fallback")
        .unwrap();
    assert_eq!(
        (
            fallback.source_block_id.clone(),
            fallback.origin,
            fallback.inheritance_depth,
            fallback.conflicted,
        ),
        (
            view_fallback.0.clone(),
            PropertyOrigin::Catalog,
            view_fallback.2,
            view_fallback.3,
        ),
        "Rust resolver provenance matches the SQL view and refreshed cache"
    );
    assert_eq!(view_fallback.1, "catalog");
    // The heading's wrong-typed value is nearer than `!unset`, so the walk reaches it.
    let expected_unset = (Some(heading_id.clone()), "line".to_string(), 0, true);
    for table in ["effective_properties", "cache_effective_properties"] {
        assert_eq!(
            sql_provenance(table, "field_unset_after_invalid"),
            expected_unset,
            "{table} points at the wrong-typed scope"
        );
    }
    let unset_after_invalid = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap()
        .into_iter()
        .find(|property| property.key == "field_unset_after_invalid")
        .unwrap();
    assert_eq!(
        unset_after_invalid.source_block_id,
        Some(heading_id.clone())
    );
    assert_eq!(unset_after_invalid.origin, PropertyOrigin::Line);
    assert_eq!(unset_after_invalid.inheritance_depth, 0);
    assert_eq!(
        unset_after_invalid.conflict_kind.as_deref(),
        Some("invalid_type")
    );
    for table in ["effective_properties", "cache_effective_properties"] {
        let value_type: String = index
            .conn
            .query_row(
                &format!(
                    "SELECT value_type FROM {table} WHERE scope_id=?1 AND key='field_text_union'"
                ),
                [&heading_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value_type, "text", "{table} keeps the schema type");
    }
    let rust_value_type = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap()
        .into_iter()
        .find(|property| property.key == "field_text_union")
        .unwrap()
        .value_type;
    assert_eq!(rust_value_type, crate::metadata::PropertyType::Text);
    let offset_heading = index
        .reader()
        .unwrap()
        .blocks("Target.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Offset"))
        .unwrap()
        .block
        .block_id;
    let lower_t_value = "2025-01-01t00:00:00Z";
    assert!(chrono::DateTime::parse_from_rfc3339(lower_t_value).is_ok());
    for (key, expected_value) in [
        ("field_datetime_min", Some("2024-01-01T00:30:00+01:00")),
        ("field_datetime_max", Some("2023-12-31T23:45:00Z")),
        ("field_datetime_lower_z_max", Some("2025-01-01T00:00:00z")),
        ("field_datetime_lower_t_max", Some(lower_t_value)),
    ] {
        let read_sql_value = |table: &str| {
            let sql = format!("SELECT value_text FROM {table} WHERE scope_id=?1 AND key=?2");
            index
                .conn
                .query_row(&sql, [&offset_heading, key], |row| {
                    row.get::<_, Option<String>>(0)
                })
                .unwrap()
        };
        let view_value = read_sql_value("effective_properties");
        let cache_value = read_sql_value("cache_effective_properties");
        let resolver_property = index
            .reader()
            .unwrap()
            .effective_properties(&offset_heading)
            .unwrap()
            .into_iter()
            .find(|property| property.key == key)
            .unwrap();
        assert_eq!(
            view_value.as_deref(),
            expected_value,
            "Appendix A view for {key}"
        );
        assert_eq!(
            cache_value.as_deref(),
            expected_value,
            "effective-property cache for {key}"
        );
        assert_eq!(
            resolver_property.value,
            expected_value.map(|value| Value::String(value.into())),
            "Rust resolver for {key}: {resolver_property:?}"
        );
    }
    let view_depths = sql_depths("effective_properties");
    let cache_depths = sql_depths("cache_effective_properties");
    assert_eq!(view_depths, cache_depths, "effective-property cache depths");
    assert_eq!(view_depths, rust_depths, "Rust resolver depths");
    for (key, expected_depth) in [
        ("field_override", 0),
        ("field_union", 0),
        ("field_intersect", 0),
        ("field_min", 0),
        ("field_max", 0),
        ("field_override_unset", 0),
        ("field_unset", 0),
    ] {
        assert_eq!(
            view_depths.get(key),
            Some(&expected_depth),
            "depth for {key}"
        );
    }
    let storage_source: (Option<String>, String) = index
        .conn
        .query_row(
            "SELECT source_scope_id,origin FROM effective_properties
                  WHERE scope_id=?1 AND key='field_store_override'",
            [&heading_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(storage_source, (Some(heading_id.clone()), "catalog".into()));

    let resolved = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap();
    let invalid = resolved
        .iter()
        .find(|property| property.key == "field_invalid")
        .unwrap();
    assert!(invalid.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "merge_value_type"
            && diagnostic.severity == Some(DiagnosticSeverity::Info)
            && diagnostic.message.contains("field_invalid")
            && diagnostic.message.contains(&heading_id)
    }));
    let datetime = resolved
        .iter()
        .find(|property| property.key == "field_datetime")
        .unwrap();
    assert!(datetime.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "merge_value_type"
            && diagnostic.severity == Some(DiagnosticSeverity::Info)
            && diagnostic.message.contains("field_datetime")
            && diagnostic.message.contains(&heading_id)
    }));
    let date = resolved
        .iter()
        .find(|property| property.key == "field_date_min")
        .unwrap();
    assert!(date.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "merge_value_type"
            && diagnostic.severity == Some(DiagnosticSeverity::Info)
            && diagnostic.message.contains("field_date_min")
            && diagnostic.message.contains(&heading_id)
    }));
    let ignored_min = resolved
        .iter()
        .find(|property| property.key == "field_min_ignored")
        .unwrap();
    assert_eq!(ignored_min.value, None);
    assert!(ignored_min.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "merge_value_type"
            && diagnostic.severity == Some(DiagnosticSeverity::Info)
            && diagnostic.message.contains("field_min_ignored")
            && diagnostic.message.contains(&heading_id)
    }));
    let null_intersect = resolved
        .iter()
        .find(|property| property.key == "field_null_intersect")
        .unwrap();
    assert!(null_intersect.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "merge_value_type"
            && diagnostic.severity == Some(DiagnosticSeverity::Info)
            && diagnostic.message.contains("field_null_intersect")
            && diagnostic.message.contains(&heading_id)
    }));
    let unset_invalid_parent = resolved
        .iter()
        .find(|property| property.key == "field_unset_invalid_parent")
        .unwrap();
    assert!(unset_invalid_parent.diagnostics.is_empty());
    let duplicate = resolved
        .iter()
        .find(|property| property.key == "field_duplicate")
        .unwrap();
    assert!(
        duplicate
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "property_conflict")
    );
    let storage = resolved
        .iter()
        .find(|property| property.key == "field_store_union")
        .unwrap();
    assert!(storage.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "storage_conflict"
            && diagnostic.message.contains("field_store_union")
            && diagnostic.message.contains(&heading_id)
    }));
    let storage_override = resolved
        .iter()
        .find(|property| property.key == "field_store_override")
        .unwrap();
    assert!(storage_override.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "storage_conflict"
            && diagnostic.block_id.as_deref() == Some(heading_id.as_str())
    }));
    let promoted: i64 = index
        .conn
        .query_row(
            "SELECT COUNT(*) FROM relation_edge_facets WHERE origin='promoted'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(promoted, 0, "promotion must not see the !unset sentinel");

    let file_id: String = index
        .conn
        .query_row(
            "SELECT file_id FROM files WHERE path='Target.md'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let max_ordinal: i64 = index
        .conn
        .query_row(
            "SELECT COALESCE(MAX(ordinal),-1) FROM blocks WHERE file_id=?1",
            [&file_id],
            |row| row.get(0),
        )
        .unwrap();
    for depth in (1..=128).rev() {
        let block_id = format!("boundary-{depth}");
        let parent_id = (depth < 128).then(|| format!("boundary-{}", depth + 1));
        index
            .conn
            .execute(
                "INSERT INTO blocks(block_id,file_id,parent_id,ordinal,kind,task_status,
                       line_start,line_end,byte_start,byte_end,authored_anchor,anchor_status,heading_path)
                     VALUES(?1,?2,?3,?4,'paragraph',NULL,1,1,0,0,NULL,NULL,NULL)",
                params![block_id, file_id, parent_id, max_ordinal + 129 - depth],
            )
            .unwrap();
    }
    index
        .conn
        .execute(
            "UPDATE blocks SET parent_id='boundary-1' WHERE block_id=?1",
            [&offset_heading],
        )
        .unwrap();
    index
            .conn
            .execute(
                "INSERT INTO properties(file_id,scope_id,key,origin,value_type,value_text,
                   value_num,value_json,byte_start,byte_end,conflict)
                 VALUES(?1,'boundary-128','field_union','line','list',NULL,NULL,'[\"far\"]',NULL,NULL,0)",
                [&file_id],
            )
            .unwrap();
    let tx = index.conn.transaction().unwrap();
    delete_query_caches_for_file(&tx, &file_id).unwrap();
    refresh_note_query_caches(
        &tx,
        &file_id,
        &Analysis::default(),
        std::slice::from_ref(&offset_heading),
    )
    .unwrap();
    tx.commit().unwrap();

    let depth_row = |table: &str| {
        let sql = format!(
            "SELECT value_json,limit_exceeded,source_scope_id,origin,depth
                   FROM {table}
                  WHERE scope_id=?1 AND key='field_union'"
        );
        index
            .conn
            .query_row(&sql, [&offset_heading], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, bool>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, u32>(4)?,
                ))
            })
            .optional()
            .unwrap()
            .unwrap_or_else(|| panic!("{table} omitted the depth-limited property row"))
    };
    let view_depth_row = depth_row("effective_properties");
    let cache_depth_row = depth_row("cache_effective_properties");
    assert_eq!(
        view_depth_row, cache_depth_row,
        "refreshed cache matches the view"
    );
    assert_eq!(
        view_depth_row,
        (None, true, Some("boundary-128".into()), "line".into(), 128),
        "the SQL view keeps a diagnostic row without a partial value"
    );
    let boundary_union = index
        .reader()
        .unwrap()
        .effective_properties(&offset_heading)
        .unwrap()
        .into_iter()
        .find(|property| property.key == "field_union")
        .expect("Rust resolver must keep the depth-limited property row");
    let limit_reported = boundary_union.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "scope_depth_limit"
            && diagnostic.severity == Some(DiagnosticSeverity::Info)
    });
    assert_eq!(
        (
            boundary_union.value.is_none(),
            limit_reported,
            boundary_union.source_block_id.as_deref(),
            boundary_union.origin,
            boundary_union.inheritance_depth,
        ),
        (
            view_depth_row.0.is_none(),
            view_depth_row.1,
            view_depth_row.2.as_deref(),
            PropertyOrigin::Line,
            view_depth_row.4,
        ),
        "Rust resolver, SQL view, and refreshed cache agree at the depth limit"
    );
}

#[test]
fn depth_limited_provenance_matches_views_cache_and_resolver_in_every_mode() {
    const MODES: [&str; 5] = ["override", "union", "intersect", "min", "max"];
    // (name, [(scope, number)]); an empty scope is the file root.
    let placements: [(&str, &[(&str, i64)]); 7] = [
        ("boundary", &[("scope-128", 1)]),
        ("root", &[("", 1)]),
        ("boundary_low", &[("scope-128", 1), ("", 5)]),
        ("boundary_high", &[("scope-128", 5), ("", 1)]),
        ("tie", &[("scope-128", 1), ("", 1)]),
        ("near", &[("scope-10", 3), ("scope-128", 1), ("", 5)]),
        ("near_root", &[("scope-10", 3), ("", 1)]),
    ];
    let vault_dir = tempfile::tempdir().unwrap();
    let schemas = vault_dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    let mut fields = serde_json::Map::new();
    for mode in MODES {
        for (name, _) in placements {
            let kind = if matches!(mode, "union" | "intersect") {
                "array"
            } else {
                "number"
            };
            fields.insert(
                format!("{mode}_{name}"),
                serde_json::json!({"type":kind,"x-notes":{"merge":mode}}),
            );
        }
    }
    fs::write(
            schemas.join("fixture.schema.json"),
            serde_json::json!({"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":fields})
                .to_string(),
        )
        .unwrap();
    fs::write(vault_dir.path().join("Alpha.md"), "## Heading\n").unwrap();
    let vault = Vault::open(vault_dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&vault_dir);
    index.sync(&vault).unwrap();
    let heading_id = index.reader().unwrap().blocks("Alpha.md").unwrap().blocks[0]
        .block
        .block_id
        .clone();
    let file_id: String = index
        .conn
        .query_row(
            "SELECT file_id FROM files WHERE path='Alpha.md'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    for depth in (1..=128).rev() {
        index
            .conn
            .execute(
                "INSERT INTO blocks(block_id,file_id,parent_id,ordinal,kind,task_status,
                       line_start,line_end,byte_start,byte_end,authored_anchor,anchor_status,heading_path)
                     VALUES(?1,?2,?3,?4,'paragraph',NULL,1,1,0,0,NULL,NULL,NULL)",
                params![
                    format!("scope-{depth}"),
                    file_id,
                    (depth < 128).then(|| format!("scope-{}", depth + 1)),
                    1000 - depth
                ],
            )
            .unwrap();
    }
    index
        .conn
        .execute(
            "UPDATE blocks SET parent_id='scope-1' WHERE block_id=?1",
            [&heading_id],
        )
        .unwrap();
    for mode in MODES {
        for (name, scopes) in placements {
            for (scope, number) in scopes {
                let list = matches!(mode, "union" | "intersect");
                index
                    .conn
                    .execute(
                        "INSERT INTO properties(file_id,scope_id,key,origin,value_type,
                               value_num,value_json,conflict)
                             VALUES(?1,?2,?3,'line',?4,?5,?6,0)",
                        params![
                            file_id,
                            if scope.is_empty() {
                                file_id.as_str()
                            } else {
                                scope
                            },
                            format!("{mode}_{name}"),
                            if list { "list" } else { "number" },
                            (!list).then_some(*number),
                            list.then(|| format!("[{number}]")),
                        ],
                    )
                    .unwrap();
            }
        }
    }
    let tx = index.conn.transaction().unwrap();
    delete_query_caches_for_file(&tx, &file_id).unwrap();
    refresh_note_query_caches(
        &tx,
        &file_id,
        &Analysis::default(),
        std::slice::from_ref(&heading_id),
    )
    .unwrap();
    tx.commit().unwrap();

    type Row = (String, bool, Option<String>, u32, bool);
    let rows = |table: &str| -> BTreeSet<Row> {
        let sql = format!(
            "SELECT key,limit_exceeded,
                  CASE WHEN source_scope_id IN (SELECT file_id FROM files) THEN NULL ELSE source_scope_id END,depth,has_conflict
                   FROM {table} WHERE scope_id=?1"
        );
        index
            .conn
            .prepare(&sql)
            .unwrap()
            .query_map([&heading_id], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let view = rows("effective_properties");
    assert_eq!(view.len(), MODES.len() * placements.len());
    assert_eq!(view, rows("cache_effective_properties"), "cache");
    let resolved = index
        .reader()
        .unwrap()
        .effective_properties(&heading_id)
        .unwrap()
        .into_iter()
        .map(|p| {
            let limited =
                p.value.is_none() && p.diagnostics.iter().any(|d| d.code == "scope_depth_limit");
            (
                p.key,
                limited,
                p.source_block_id,
                p.inheritance_depth,
                p.conflicted,
            )
        })
        .collect::<BTreeSet<Row>>();
    let only_view = view.difference(&resolved).collect::<Vec<_>>();
    let only_rust = resolved.difference(&view).collect::<Vec<_>>();
    assert!(
        only_view.is_empty() && only_rust.is_empty(),
        "view only: {only_view:#?}\nresolver only: {only_rust:#?}"
    );
}

#[test]
fn block_keys_reject_cycles_and_id_collisions() {
    let dir = audit_vault(&[("Alpha.md", "# Alpha\n\ntext\n")]);
    let (_d, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let file_id: String = idx
        .conn
        .query_row("SELECT file_id FROM files", [], |r| r.get(0))
        .unwrap();
    let insert = |id: &str, parent: Option<&str>, ordinal: i64| {
        idx.conn.execute(
            "INSERT INTO blocks(block_id,file_id,parent_id,ordinal,kind,line_start,line_end,byte_start,byte_end)
             VALUES(?1,?2,?3,?4,'paragraph',1,1,0,1)",
            rusqlite::params![id, file_id, parent, ordinal],
        )
    };
    insert("x:1", None, 100).unwrap();
    insert("x:2", Some("x:1"), 101).unwrap();
    // a block id may not equal a file id
    assert!(insert(&file_id, None, 102).is_err());
    // a block may not be its own parent
    assert!(insert("x:3", Some("x:3"), 103).is_err());
    // re-parenting x:1 under its own child is a cycle
    assert!(
        idx.conn
            .execute("UPDATE blocks SET parent_id='x:2' WHERE block_id='x:1'", [])
            .is_err()
    );
    // a file id may not equal an existing block id
    assert!(idx
        .conn
        .execute(
            "INSERT INTO files(file_id,path,size,content_hash,title,title_key,revision,line_ending) VALUES('x:1','Z.md',0,'h','Z','z',1,'lf')",
            []
        )
        .is_err());
}

#[test]
fn scopes_follow_files_and_blocks_and_properties_reference_them() {
    let dir = audit_vault(&[("Alpha.md", "---\nstatus: open\n---\n# Alpha\n\ntext\n")]);
    let (_d, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let count = |sql: &str| -> i64 { idx.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(
        count("SELECT COUNT(*) FROM scopes WHERE scope_kind='file'"),
        1
    );
    assert_eq!(
        count("SELECT COUNT(*) FROM scopes WHERE scope_kind='block'"),
        count("SELECT COUNT(*) FROM blocks")
    );
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM properties p JOIN files f ON f.file_id=p.scope_id WHERE p.scope_id=p.file_id"
        ),
        count("SELECT COUNT(*) FROM properties WHERE scope_id=file_id")
    );
    idx.conn.execute("DELETE FROM files", []).unwrap();
    assert_eq!(count("SELECT COUNT(*) FROM scopes"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM properties"), 0);
}

#[test]
fn search_finds_a_note_by_its_tags() {
    let dir = audit_vault(&[
        ("Alpha.md", "---\ntags: [topicone]\n---\nplain body\n"),
        ("Beta.md", "plain body #topictwo\n"),
        ("Gamma.md", "plain body\n"),
    ]);
    let (_d, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let reader = idx.reader().unwrap();
    assert_eq!(reader.search("topicone", 10).unwrap(), vec!["Alpha.md"]);
    assert_eq!(reader.search("topictwo", 10).unwrap(), vec!["Beta.md"]);
}

#[test]
fn integers_beyond_two_to_the_53_are_stored_and_read_exactly() {
    let big = 9_007_199_254_740_993_i64; // 2^53 + 1, not representable as f64
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "count":{"type":"number"}}}"#,
        ),
        ("Alpha.md", "---\ncount: 9007199254740993\n---\nbody\n"),
        ("Beta.md", "---\ncount: 7\n---\nbody\n"),
    ]);
    let (_d, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let row = |path: &str| -> (Option<f64>, Option<i64>) {
        idx.conn
            .query_row(
                "SELECT p.value_num,p.value_int FROM properties p JOIN files f ON f.file_id=p.file_id
                 WHERE f.path=?1 AND p.key='count'",
                [path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    };
    assert_eq!(row("Alpha.md"), (None, Some(big)));
    assert_eq!(row("Beta.md"), (Some(7.0), None));
    let reader = idx.reader().unwrap();
    let alpha = reader.note_properties(&{
        let id: String = idx
            .conn
            .query_row("SELECT file_id FROM files WHERE path='Alpha.md'", [], |r| {
                r.get(0)
            })
            .unwrap();
        id
    });
    let value = alpha
        .unwrap()
        .into_iter()
        .find(|p| p.key == "count")
        .unwrap()
        .value;
    assert_eq!(value, Some(serde_json::json!(big)));
}

#[test]
fn effective_property_json_sends_big_integers_as_strings() {
    let property = |value: serde_json::Value| crate::metadata::EffectiveProperty {
        key: "count".into(),
        value_type: PropertyType::Number,
        value: Some(value),
        source: None,
        source_block_id: None,
        origin: PropertyOrigin::Frontmatter,
        axis: None,
        inheritance_depth: 0,
        conflicted: false,
        conflict_kind: None,
        diagnostics: Vec::new(),
    };
    let json = |value| serde_json::to_value(property(value)).unwrap()["value"].clone();
    assert_eq!(
        json(serde_json::json!(9_007_199_254_740_993_i64)),
        "9007199254740993"
    );
    assert_eq!(
        json(serde_json::json!(-9_007_199_254_740_993_i64)),
        "-9007199254740993"
    );
    assert_eq!(
        json(serde_json::json!([9_007_199_254_740_993_i64, 3])),
        serde_json::json!(["9007199254740993", 3])
    );
    assert_eq!(
        json(serde_json::json!(9_007_199_254_740_992_i64)),
        9_007_199_254_740_992_i64
    );
    assert_eq!(json(serde_json::json!(1.5)), 1.5);
}

#[test]
fn conflicted_properties_record_why() {
    let dir = audit_vault(&[(
        "Alpha.md",
        "---\nfield_duplicate: One\nfield_duplicate: Two\nfield_ok: fine\n---\nbody\n",
    )]);
    let (_d, mut idx) = index_for(&dir);
    idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let kinds: Vec<(String, Option<String>, bool)> = idx
        .conn
        .prepare("SELECT key,conflict_kind,conflict FROM properties ORDER BY key,prop_id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(
        kinds
            .iter()
            .filter(|(key, ..)| key == "field_duplicate")
            .all(|(_, kind, conflict)| *conflict && kind.as_deref() == Some("duplicate"))
    );
    assert!(
        kinds
            .iter()
            .filter(|(key, ..)| key == "field_ok")
            .all(|(_, kind, conflict)| !*conflict && kind.is_none())
    );
    let file_id: String = idx
        .conn
        .query_row("SELECT file_id FROM files", [], |r| r.get(0))
        .unwrap();
    let properties = idx.reader().unwrap().note_properties(&file_id).unwrap();
    let duplicate = properties
        .iter()
        .find(|p| p.key == "field_duplicate")
        .unwrap();
    assert!(duplicate.conflicted);
    assert_eq!(duplicate.conflict_kind.as_deref(), Some("duplicate"));
}

#[test]
fn in_degree_distinct_and_in_edge_count_exclude_self_edges_and_count_occurrences() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "relation_a":{"type":"array","items":{"type":"string"},"x-notes":{"kind":"link"}},
                  "distinct":{"type":"number","x-notes":{"formula":"in_degree_distinct"}},
                  "edges":{"type":"number","x-notes":{"formula":"in_edge_count"}}
                }}"#,
        ),
        (".notes-app/predicates.json", r#"{"relation_a":{}}"#),
        (
            "Alpha.md",
            "---\nrelation_a: [\"[[Echo]]\", \"[[Echo]]\"]\n---\n",
        ),
        ("Bravo.md", "---\nrelation_a: [\"[[Echo]]\"]\n---\n"),
        ("Echo.md", "---\nrelation_a: [\"[[Echo]]\"]\n---\n"),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let page = index
        .reader()
        .unwrap()
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: vec!["distinct".into(), "edges".into()],
                cursor: None,
                page_size: 100,
                today: "2026-12-12".into(),
                note: None,
            },
        )
        .unwrap();
    let echo = audit_row(&page, "Echo.md");
    assert_eq!(echo.formulas["distinct"].value, FormulaValue::Number(2.0));
    assert_eq!(echo.formulas["edges"].value, FormulaValue::Number(3.0));
    let alpha = audit_row(&page, "Alpha.md");
    assert_eq!(alpha.formulas["distinct"].value, FormulaValue::Number(0.0));
    assert_eq!(alpha.formulas["edges"].value, FormulaValue::Number(0.0));

    // The formulas agree with the contract's `note_link_metrics` definitions run on the live
    // stored edges.
    let mut stmt = index
        .conn
        .prepare(
            "SELECT f.path,
               (SELECT COUNT(DISTINCT (re.predicate || char(0) || re.source_file_id)) FROM relation_edges re WHERE re.target_file_id = f.file_id AND re.source_file_id <> f.file_id AND re.origin IN ('authored', 'promoted', 'both')),
               (SELECT COUNT(*) FROM relation_edges re WHERE re.target_file_id = f.file_id AND re.source_file_id <> f.file_id AND re.origin IN ('authored', 'promoted', 'both'))
             FROM files f",
        )
        .unwrap();
    let contract: Vec<(String, i64, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(contract.len(), 3);
    for (path, distinct, edges) in contract {
        let row = audit_row(&page, &path);
        assert_eq!(
            row.formulas["distinct"].value,
            FormulaValue::Number(distinct as f64),
            "{path}"
        );
        assert_eq!(
            row.formulas["edges"].value,
            FormulaValue::Number(edges as f64),
            "{path}"
        );
    }
}

/// Stored relations as `(predicate, source path, target path)`.
fn stored_relations(index: &Index) -> Vec<(String, String, Option<String>)> {
    let mut stmt = index
        .conn
        .prepare(
            "SELECT e.predicate,s.path,t.path FROM relation_edges e
               JOIN files s ON s.file_id=e.source_file_id
               LEFT JOIN files t ON t.file_id=e.target_file_id
              ORDER BY e.predicate,s.path,t.path",
        )
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn undeclared_typed_links_are_relations_in_a_plain_vault() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "- linked:: [[B]]\n").unwrap();
    fs::write(dir.path().join("B.md"), "Body.\n").unwrap();
    fs::write(
        dir.path().join("C.md"),
        "---\nmany: [\"[[A]]\", \"[[B]]\"]\nwords: [one, two]\n---\n[[A]]\n",
    )
    .unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();

    let edge = |predicate: &str, source: &str, target: &str| {
        (
            predicate.to_string(),
            source.to_string(),
            Some(target.to_string()),
        )
    };
    assert_eq!(
        stored_relations(&index),
        vec![
            edge("linked", "A.md", "B.md"),
            edge("many", "C.md", "A.md"),
            edge("many", "C.md", "B.md"),
        ]
    );
    let inferred: i64 = index
        .conn
        .query_row("SELECT COUNT(*) FROM cache_inferred_edges", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(inferred, 0);
}

#[test]
fn the_first_and_last_undeclared_relation_come_and_go_incrementally() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "Body.\n").unwrap();
    fs::write(dir.path().join("B.md"), "Body.\n").unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(stored_relations(&index).len(), 0);

    fs::write(dir.path().join("A.md"), "- linked:: [[B]]\n").unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(stored_relations(&index).len(), 1);
    assert_query_caches_match_oracles(&index);

    fs::write(dir.path().join("A.md"), "Nothing here.\n").unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(stored_relations(&index).len(), 0);
    let cached: i64 = index
        .conn
        .query_row("SELECT COUNT(*) FROM cached_relation_edges", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(cached, 0);
}

/// The inspector edits a list by position, so what a note writes must reach it unchanged.
#[test]
fn what_points_at_a_note_never_joins_the_value_it_writes() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"parent":{"inverse":"child"}}"#,
    )
    .unwrap();
    for (name, text) in [
        (
            "Delta.md",
            "---\nowner:\n  - \"[[Zed]]\"\n  - \"[[Gamma]]\"\n---\n",
        ),
        ("Eta.md", "---\nowner: \"[[Delta]]\"\n---\n"),
        (
            "Item.md",
            "---\nchild:\n  - \"[[Zed]]\"\n  - \"[[Gamma]]\"\n---\n",
        ),
        ("Early.md", "---\nparent: \"[[Item]]\"\n---\n"),
        ("Gamma.md", "Body.\n"),
        ("Zed.md", "Body.\n"),
    ] {
        fs::write(dir.path().join(name), text).unwrap();
    }
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let rows = |path: &str, key: &str| {
        reader
            .property_inspector_with_context(&vault, path, None, None, "2026-12-24")
            .unwrap()
            .properties
            .into_iter()
            .filter(|property| property.key == key)
            .map(|property| {
                (
                    property.origin == PropertyOrigin::Virtual,
                    property.value.unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let json = |value: &[&str]| serde_json::json!(value);

    let written = json(&["[[Zed]]", "[[Gamma]]"]);
    // Undeclared: what points here is listed under the same name, beside the written value.
    assert_eq!(
        rows("Delta.md", "owner"),
        vec![(false, written.clone()), (true, json(&["[[Eta]]"]))]
    );
    // Declared inverse: the same, although queries read both together.
    assert_eq!(
        rows("Item.md", "child"),
        vec![(false, written.clone()), (true, json(&["[[Early]]"]))]
    );
    assert_eq!(
        rows("Gamma.md", "owner"),
        vec![(true, json(&["[[Delta]]"]))]
    );

    let page = reader
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 10,
                today: "2026-12-24".into(),
                note: None,
            },
        )
        .unwrap();
    let cell = |note: &str, key: &str| {
        let row = page.rows.iter().find(|row| row.note == note).unwrap();
        let found = row.properties.iter().find(|property| property.key == key);
        found.unwrap().value.clone().unwrap()
    };
    // An undeclared relation is plain, so a table shows only what the note writes.
    assert_eq!(cell("Delta.md", "owner"), written);
    assert_eq!(
        cell("Item.md", "child"),
        json(&["[[Early]]", "[[Gamma]]", "[[Zed]]"])
    );
    assert_eq!(cell("Gamma.md", "owner"), json(&["[[Delta]]"]));
}

fn indexed_id(index: &Index, path: &str) -> String {
    index
        .conn
        .query_row("SELECT file_id FROM files WHERE path=?1", [path], |row| {
            row.get(0)
        })
        .unwrap()
}

#[test]
fn a_reused_path_does_not_collide_with_the_note_renamed_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let device = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "first").unwrap();
    let catalog = Catalog::open(dir.path(), &device.path().join("device.json")).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index
        .sync_with_catalog(&Vault::open(dir.path()).unwrap(), &catalog)
        .unwrap();
    let first = indexed_id(&index, "A.md");

    // Another device renames the note and starts a new one under the old name.
    catalog.transition_note_identity("A.md", "B.md").unwrap();
    fs::rename(dir.path().join("A.md"), dir.path().join("B.md")).unwrap();
    fs::write(dir.path().join("A.md"), "second").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();

    assert_eq!(indexed_id(&index, "B.md"), first);
    let second = indexed_id(&index, "A.md");
    assert_ne!(second, first);
    index.rebuild_with_catalog(&vault, &catalog).unwrap();
    assert_eq!(indexed_id(&index, "A.md"), second);
}

#[test]
fn after_an_outside_rename_the_index_takes_the_catalog_id() {
    let dir = tempfile::tempdir().unwrap();
    let device = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "same text").unwrap();
    let catalog = Catalog::open(dir.path(), &device.path().join("device.json")).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index
        .sync_with_catalog(&Vault::open(dir.path()).unwrap(), &catalog)
        .unwrap();

    fs::rename(dir.path().join("A.md"), dir.path().join("B.md")).unwrap();
    let report = index
        .sync_with_catalog(&Vault::open(dir.path()).unwrap(), &catalog)
        .unwrap();

    assert_eq!(report.renamed, [("A.md".to_string(), "B.md".to_string())]);
    assert_eq!(
        indexed_id(&index, "B.md"),
        catalog.note_identity_for_path("B.md").unwrap().id
    );
}

#[test]
fn a_chain_of_aliases_is_listed_in_one_step() {
    let vault_dir = tempfile::tempdir().unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(vault_dir.path(), &index_dir.path().join("device.json")).unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
    catalog.add_alias("first", "second").unwrap();
    catalog.add_alias("second", "third").unwrap();

    index
        .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
        .unwrap();

    let rows = index
        .conn
        .prepare("SELECT alias_id, canonical_id FROM block_aliases ORDER BY alias_id")
        .unwrap()
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        rows,
        [
            ("first".to_string(), "third".to_string()),
            ("second".to_string(), "third".to_string())
        ]
    );
}

#[test]
fn files_and_blocks_carry_revision_line_ending_heading_level_and_task_counts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Alpha.md");
    fs::write(&path, "## Group\r\n\r\n- [x] item\r\n- [?] entry\r\n").unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let file = |index: &Index| -> (i64, String) {
        index
            .conn
            .query_row("SELECT revision,line_ending FROM files", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap()
    };
    assert_eq!(file(&index), (1, "crlf".to_string()));
    let blocks = |index: &Index| -> Vec<(String, Option<i64>, Option<String>)> {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT kind,heading_level,task_counts FROM blocks
                  WHERE kind IN ('heading','task') ORDER BY ordinal",
            )
            .unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    assert_eq!(
        blocks(&index),
        [
            ("heading".to_string(), Some(2), None),
            ("task".to_string(), None, Some("complete".to_string())),
            ("task".to_string(), None, Some("open".to_string())),
        ]
    );
    fs::write(&path, "## Group\n\r\nchanged\n").unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(file(&index), (2, "mixed".to_string()));
}

#[test]
fn stored_link_targets_follow_notes_that_appear_move_and_disappear() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "[[Bravo#Part|shown]] ![[Bravo]] [entry](Bravo.md) [[Alpha]] [[Missing]]\n",
    )
    .unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    let mut sync = || {
        index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
        let mut stmt = index
            .conn
            .prepare(
                "SELECT l.target_raw,t.path,l.target_anchor,l.is_embed
                   FROM links l LEFT JOIN files t ON t.file_id=l.target_file_id
                  ORDER BY l.byte_start",
            )
            .unwrap();

        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, bool>(3)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
    };
    let paths = |links: &[(String, Option<String>, Option<String>, bool)]| {
        links.iter().map(|link| link.1.clone()).collect::<Vec<_>>()
    };
    let alpha = Some("Alpha.md".to_string());
    let links = sync();
    assert_eq!(paths(&links), [None, None, None, alpha.clone(), None]);
    assert_eq!(links[0].2.as_deref(), Some("Part"));
    assert_eq!(
        links.iter().map(|link| link.3).collect::<Vec<_>>(),
        [false, true, false, false, false]
    );

    fs::write(dir.path().join("Bravo.md"), "text\n").unwrap();
    let bravo = Some("Bravo.md".to_string());
    assert_eq!(
        paths(&sync()),
        [bravo.clone(), bravo.clone(), bravo, alpha.clone(), None]
    );

    fs::rename(dir.path().join("Bravo.md"), dir.path().join("Missing.md")).unwrap();
    let missing = Some("Missing.md".to_string());
    assert_eq!(paths(&sync()), [None, None, None, alpha.clone(), missing]);

    fs::remove_file(dir.path().join("Missing.md")).unwrap();
    assert_eq!(paths(&sync()), [None, None, None, alpha, None]);
}

#[test]
fn relation_caches_hold_note_ids_and_read_back_current_paths() {
    let (dir, _index_dir, mut index) = indexed(&[
        ("Alpha.md", "---\npeer: \"[[Bravo]]\"\n---\n"),
        ("Bravo.md", "text\n"),
    ]);
    let rows = |index: &Index| -> (bool, String, String) {
        index
            .conn
            .query_row(
                "SELECT c.source_node=f.file_id,v.source_path,v.target_path
                   FROM cache_relation_edges c
                   JOIN cached_relation_edges v ON v.cache_id=c.cache_id
                   JOIN files f ON f.path=v.source_path",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    };
    assert_eq!(rows(&index), (true, "Alpha.md".into(), "Bravo.md".into()));
    fs::rename(dir.path().join("Alpha.md"), dir.path().join("Delta.md")).unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(rows(&index), (true, "Delta.md".into(), "Bravo.md".into()));
    assert_query_caches_match_oracles(&index);
}

/// REQ-STO-25. The schema is one file, and nothing the app runs afterwards may change what it
/// declares: a bulk rebuild drops two cache indexes and creates them again.
#[test]
fn the_index_the_app_builds_is_the_contract_schema() {
    let objects = |conn: &Connection| -> BTreeSet<(String, String, String)> {
        let mut stmt = conn
            .prepare("SELECT type,name,sql FROM sqlite_master WHERE sql IS NOT NULL")
            .unwrap();
        stmt.query_map([], |row| {
            let sql: String = row.get(2)?;
            Ok((
                row.get(0)?,
                row.get(1)?,
                sql.split_whitespace().collect::<String>(),
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    };
    let contract = Connection::open_in_memory().unwrap();
    contract
        .execute_batch(include_str!("../../../../docs/contracts/schema.sql"))
        .unwrap();
    let dir = sample();
    let (_index_dir, mut index) = index_for(&dir);
    assert_eq!(objects(&index.conn), objects(&contract), "as created");
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    assert_eq!(
        objects(&index.conn),
        objects(&contract),
        "after a bulk sync"
    );
}

/// The panel shows the written value, but its formulas and rules read what a table reads:
/// the written value together with a declared inverse (REQ-ONT-04).
#[test]
fn the_inspector_derives_from_the_same_values_as_a_table() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"parent":{"inverse":"child"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/fixture.schema.json"),
        r#"{
          "$id": "fixture",
          "x-notes": {"match": [{"property": "kind", "equals": "item"}]},
          "properties": {
            "seen": {"type": "array", "x-notes": {"formula": "property(\"child\")"}}
          }
        }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/rules/derive.toml"),
        "[[derive]]\nid = 'copy'\nwhen = 'property(\"kind\") == \"item\"'\nset = { marked = 'yes' }\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Item.md"),
        "---\nkind: item\nchild:\n  - \"[[Zed]]\"\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Early.md"),
        "---\nparent: \"[[Item]]\"\n---\n",
    )
    .unwrap();
    fs::write(dir.path().join("Zed.md"), "Body.\n").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();

    let properties = reader
        .property_inspector_with_context(&vault, "Item.md", None, None, "2026-12-24")
        .unwrap()
        .properties;
    let page = reader
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 10,
                today: "2026-12-24".into(),
                note: Some("Item.md".into()),
            },
        )
        .unwrap();
    let cell = page.rows[0]
        .properties
        .iter()
        .find(|property| property.key == "seen")
        .and_then(|property| property.value.clone());
    let rows = |key: &str| {
        properties
            .iter()
            .filter(|property| property.key == key)
            .map(|property| property.value.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(cell, Some(serde_json::json!(["[[Early]]", "[[Zed]]"])));
    assert_eq!(rows("seen"), vec![cell]);
    assert_eq!(
        rows("child"),
        vec![
            Some(serde_json::json!(["[[Zed]]"])),
            Some(serde_json::json!(["[[Early]]"]))
        ]
    );
}

#[test]
fn board_columns_follow_the_declared_choices_whatever_the_row_order() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "state":{"type":"string","enum":["open","doing","done"]}
                }}"#,
        ),
        (
            ".notes-app/views/b.json",
            r#"{"id":"b","name":"B","kind":"board","source":{"folder":"Group/**"},"group_by":"state"}"#,
        ),
        ("Group/A.md", "---\nstate: done\n---\n"),
        ("Group/B.md", "no state\n"),
        ("Group/C.md", "---\nstate: zed\n---\n"),
        ("Group/D.md", "---\nstate: doing\n---\n"),
        ("Group/E.md", "---\nstate: open\n---\n"),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let result = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "b".into(),
                focused_note: None,
                cursor: None,
                page_size: 100,
                today: "2026-12-07".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();
    let columns = result
        .groups
        .iter()
        .map(|group| group.value.as_ref().and_then(Value::as_str))
        .collect::<Vec<_>>();
    assert_eq!(
        columns,
        [Some("open"), Some("doing"), Some("done"), Some("zed"), None]
    );
}

#[test]
fn a_board_keeps_equal_numbers_in_one_column_wherever_they_come_from() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{
                  "rank":{"type":"number","default":3},
                  "size":{"type":"number","x-notes":{"formula":"1 + 2"}}}}"#,
        ),
        (
            ".notes-app/views/rank.json",
            r#"{"id":"rank","name":"Rank","kind":"board","source":{"folder":"Group/**"},"group_by":"rank"}"#,
        ),
        (
            ".notes-app/views/size.json",
            r#"{"id":"size","name":"Size","kind":"board","source":{"folder":"Group/**"},"group_by":"size"}"#,
        ),
        ("Group/Alpha.md", "---\nrank: 3\nsize: 3\n---\n"),
        ("Group/Bravo.md", "Entry.\n"),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    for id in ["rank", "size"] {
        let result = index
            .reader()
            .unwrap()
            .run_saved_view(
                &vault,
                &crate::views::SavedViewRequest {
                    id: id.into(),
                    focused_note: None,
                    cursor: None,
                    page_size: 100,
                    today: "2026-12-07".into(),
                    view: None,
                    overrides: None,
                },
            )
            .unwrap();
        assert_eq!(result.groups.len(), 1, "{id}: {:?}", result.groups);
    }
}

#[test]
fn notes_citing_a_work_are_listed_apart_from_note_links() {
    let dir = sample();
    fs::write(
        dir.path().join("Citer.md"),
        "[One](ref:reference-one/alpha) and [[Entry]].\n\n[Two](ref:reference-two/alpha)\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Second.md"),
        "[Alpha \\[one\\]](ref:reference-one/topics/alpha%20one)\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();

    let cited = || -> Vec<(String, String, u32)> {
        reader
            .citing_notes("reference-one")
            .unwrap()
            .into_iter()
            .map(|c| (c.source_path, c.article_id, c.line))
            .collect()
    };
    assert_eq!(
        cited(),
        [
            ("Citer.md".into(), "alpha".into(), 1),
            ("Second.md".into(), "topics/alpha one".into(), 1),
        ]
    );
    // A citation is not a note link.
    let from_citers = reader
        .backlinks(&vault, "Group/Entry.md")
        .unwrap()
        .into_iter()
        .filter(|link| link.source_path == "Citer.md")
        .count();
    assert_eq!(from_citers, 1);

    fs::write(dir.path().join("Citer.md"), "No citation here.\n").unwrap();
    index.sync(&vault).unwrap();
    assert_eq!(cited().len(), 1);
}

#[test]
fn search_finds_front_matter_values_and_link_targets() {
    let dir = sample();
    fs::write(
        dir.path().join("Holder.md"),
        "---\nowner: Quartz\nlist:\n  - 4711\n---\nSee [[Basalt|this]] and [there](Folder/Granite.md).\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    for word in ["quartz", "4711", "basalt", "granite"] {
        assert_eq!(reader.search(word, 10).unwrap(), ["Holder.md"], "{word}");
    }
}

#[test]
fn a_block_schema_reports_on_the_block_that_matches_it() {
    let dir = sample();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/step.schema.json"),
        r#"{"$id":"step","required":["owner"],"x-notes":{"applies_to":"block","match":[{"tag":"step"}]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Holder.md"),
        "---\ntags: [step]\n---\n- One #step\n- Two #step [owner:: Alpha]\n- Three\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let found: i64 = index
        .conn
        .query_row(
            "SELECT COUNT(*) FROM diagnostics d JOIN files f ON f.file_id=d.file_id
             WHERE f.path='Holder.md' AND d.code='required_property' AND d.scope_id IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(found, 1);
}

#[test]
fn a_block_schema_merge_mode_applies_to_the_value_inherited_at_that_block() {
    let dir = sample();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/step.schema.json"),
        r#"{"$id":"step","properties":{"rank":{"type":"number","x-notes":{"merge":"max"}}},
            "x-notes":{"applies_to":"block","match":[{"tag":"step"}]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Holder.md"),
        "---\nrank: 5\n---\n- With #step [rank:: 2]\n- Without [rank:: 2]\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let values = |line: u32| {
        let id: String = index
            .conn
            .query_row(
                "SELECT block_id FROM blocks b JOIN files f ON f.file_id=b.file_id
                 WHERE f.path='Holder.md' AND b.kind<>'list' AND b.line_start=?1",
                [line],
                |row| row.get(0),
            )
            .unwrap();
        let read = index.reader().unwrap().effective_properties(&id).unwrap();
        read.into_iter()
            .find(|property| property.key == "rank")
            .and_then(|property| property.value)
            .unwrap()
            .to_string()
    };
    let (with, without) = (values(4), values(5));
    // The block's own schema takes the larger; without it the block's value stands.
    assert!(with.starts_with('5'), "{with}");
    assert!(without.starts_with('2'), "{without}");
}

#[test]
fn a_view_where_too_deep_to_evaluate_reports_it_instead_of_dropping_rows() {
    // Depth is still reached through formula fields that read one another.
    let mut engine = FormulaEngine::default();
    engine.insert("f0", "1").unwrap();
    for i in 1..40 {
        engine
            .insert(format!("f{i}"), &format!("property(\"f{}\") + 1", i - 1))
            .unwrap();
    }
    engine.insert("where", "property(\"f39\") == 40").unwrap();
    let result = engine.evaluate("where", &FormulaData::default()).unwrap();
    assert!(view_source_verdict(&result, "Alpha.md").is_err());
}

#[test]
fn a_mirror_that_applies_only_after_an_edit_is_inferred_without_a_rebuild() {
    let dir = audit_vault(&[
        (
            ".notes-app/schemas/fixture.schema.json",
            r#"{"$id":"fixture","x-notes":{"match":[{"tag":"set"}]},"properties":{
                  "relation_b":{"type":"string","x-notes":{"kind":"link","mirror":"mirror_b"}}
                }}"#,
        ),
        ("Alpha.md", "Alpha.\n"),
        ("Bravo.md", "Bravo.\n"),
    ]);
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();

    fs::write(
        dir.path().join("Bravo.md"),
        "---\ntags: [set]\nrelation_b: \"[[Alpha]]\"\n---\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    index.sync(&vault).unwrap();

    let inverse: i64 = index
        .conn
        .query_row(
            "SELECT COUNT(*) FROM cache_inferred_edges WHERE predicate='mirror_b'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(inverse, 1);
}

#[test]
fn a_backlink_is_read_once_the_missing_note_appears_without_reading_the_source_again() {
    let (dir, _index_dir, mut index) = indexed(&[("Alpha.md", "[[Bravo]]\n")]);
    fs::write(dir.path().join("Bravo.md"), "text\n").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let report = index.sync(&vault).unwrap();
    assert_eq!(report.unchanged, 1, "Alpha was not read again");
    let found = index
        .reader()
        .unwrap()
        .backlinks(&vault, "Bravo.md")
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].source_path, "Alpha.md");
}

#[test]
fn a_reference_link_counts_as_neither_a_backlink_nor_a_relation_degree() {
    let (_dir, _index_dir, index) = indexed(&[
        ("Alpha.md", "[[ref:item|work]] [page](ref:item)\n"),
        ("item.md", "text\n"),
    ]);
    let (backlinks, degree): (i64, i64) = index
        .conn
        .query_row(
            "SELECT m.backlink_count,m.in_degree_distinct
               FROM note_link_metrics m JOIN files f ON f.file_id=m.file_id
              WHERE f.path='item.md'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((backlinks, degree), (0, 0));
}

#[test]
fn a_row_without_a_modified_time_sorts_last_in_either_direction() {
    let row = |note: &str, modified| QueryRow {
        note: note.into(),
        entity_id: note.into(),
        modified,
        block_id: None,
        kind: None,
        properties: Vec::new(),
        formulas: Default::default(),
        rules: None,
    };
    for dir in ["asc", "desc"] {
        let sort: Vec<crate::views::SavedViewSort> = serde_json::from_value(serde_json::json!(
            [{"field": {"file": "modified"}, "dir": dir}]
        ))
        .unwrap();
        let mut rows = [row("Alpha.md", None), row("Bravo.md", Some(2))];
        rows.sort_by(|a, b| view_rows::compare_saved_view_rows(a, b, &sort));
        assert_eq!(rows[0].note, "Bravo.md", "{dir}");
    }
}

#[test]
fn a_block_schema_adds_its_fields_and_computes_its_formulas_at_that_block() {
    let dir = sample();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/step.schema.json"),
        r#"{"$id":"step","properties":{
              "owner":{"type":"string"},
              "double":{"type":"number","x-notes":{"formula":"property(\"rank\") * 2"}}},
            "x-notes":{"applies_to":"block","match":[{"tag":"step"}]}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Holder.md"),
        "- With #step [rank:: 2]\n- Without [rank:: 2]\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_index_dir, mut index) = index_for(&dir);
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let read = |line: u32| {
        let inspector = reader
            .property_inspector_with_context(&vault, "Holder.md", Some(line), None, "2026-01-01")
            .unwrap();
        let double = inspector
            .properties
            .iter()
            .find(|property| property.key == "double")
            .and_then(|property| property.value.as_ref())
            .and_then(Value::as_f64);
        let fields = inspector
            .fields
            .iter()
            .map(|field| (field.key.clone(), field.computed))
            .collect::<Vec<_>>();
        (double, fields)
    };
    let (double, fields) = read(1);
    assert_eq!(double, Some(4.0));
    assert_eq!(fields, [("double".into(), true), ("owner".into(), false)]);
    assert_eq!(read(2), (None, Vec::new()));
}
