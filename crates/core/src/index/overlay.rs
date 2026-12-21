//! Ontology overlay rows derived from notes (roadmap section 9 part 4, Rekey PR 4).
//!
//! A note is its own `note` entity, an anchored block is a `block` entity, and a note's
//! title and `aliases` are its labels. Nothing here names a note type, a property or a
//! predicate. `entities.file_id` and `scope_schema_matches` cascade with the note, so a
//! deleted note leaves nothing behind; a rewrite keeps the note entity (and with it any
//! redirect that points at it) and replaces only the rows it derives.

use rusqlite::{OptionalExtension, Transaction, params};

/// Replaces the overlay rows that one note derives. Called after the note's blocks,
/// aliases and schema matches are written, for new and rewritten notes alike.
pub(super) fn write_note_overlay(
    tx: &Transaction<'_>,
    file_id: &str,
    title: &str,
    aliases: &[String],
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO entities(entity_id, entity_kind, file_id) VALUES(?1, 'note', ?1)",
        [file_id],
    )?;
    // A block that moved here from another note keeps its entity (and the redirects and
    // labels on it); the note it left stops owning it when this upsert re-points it.
    tx.execute(
        "DELETE FROM entities WHERE file_id = ?1 AND entity_kind = 'block'",
        [file_id],
    )?;
    tx.execute(
        "INSERT INTO entities(entity_id, entity_kind, file_id)
         SELECT block_id, 'block', file_id FROM blocks
          WHERE file_id = ?1 AND anchor IS NOT NULL
         ON CONFLICT(entity_id) DO UPDATE SET file_id = excluded.file_id
          WHERE entity_kind = 'block'",
        [file_id],
    )?;
    tx.execute(
        "DELETE FROM concept_labels WHERE entity_id = ?1 AND origin = 'frontmatter'",
        [file_id],
    )?;
    let mut label = tx.prepare_cached(
        "INSERT INTO concept_labels(entity_id, label, lang, kind, origin)
         VALUES(?1, ?2, '', ?3, 'frontmatter')",
    )?;
    label.execute(params![file_id, title, "pref"])?;
    for alias in aliases {
        label.execute(params![file_id, alias, "alt"])?;
    }
    tx.execute(
        "DELETE FROM scope_schema_matches WHERE file_id = ?1",
        [file_id],
    )?;
    tx.execute(
        "INSERT INTO scope_schema_matches(scope_id, file_id, schema_id, priority)
         SELECT file_id, file_id, schema_id, ordinal FROM schema_matches WHERE file_id = ?1",
        [file_id],
    )?;
    Ok(())
}

/// Replaces the scheme and concept rows from the declarations, when they changed since the
/// last sync (`metadata_state.concept_hash`).
/// Returns whether the rows were replaced.
pub(super) fn refresh_concepts(
    tx: &Transaction<'_>,
    registry: &crate::concepts::ConceptRegistry,
) -> rusqlite::Result<bool> {
    let stored: Option<String> = tx
        .query_row(
            "SELECT value FROM metadata_state WHERE key = 'concept_hash'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if stored.as_deref() == Some(registry.content_hash.as_str()) {
        return Ok(false);
    }
    // Concept entities cascade to their labels and redirects.
    tx.execute("DELETE FROM entities WHERE entity_kind = 'concept'", [])?;
    tx.execute("DELETE FROM schemes", [])?;
    let mut scheme = tx.prepare_cached(
        "INSERT INTO schemes(scheme_id, title, base_uri, pack_id, origin) VALUES(?1, ?2, ?3, ?4, ?5)",
    )?;
    for decl in registry.schemes.values() {
        let origin = if decl.from_pack { "pack" } else { "vault" };
        scheme.execute(params![
            decl.id,
            decl.title,
            decl.base_uri,
            decl.pack_id,
            origin
        ])?;
    }
    let mut entity = tx.prepare_cached(
        "INSERT INTO entities(entity_id, entity_kind, scheme_id, canonical_uri, status)
         VALUES(?1, 'concept', ?2, ?3, ?4)",
    )?;
    let mut label = tx.prepare_cached(
        "INSERT INTO concept_labels(entity_id, label, lang, kind, scope_note, origin)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for concept in &registry.concepts {
        let id = concept.entity_id();
        entity.execute(params![id, concept.scheme_id, concept.uri, concept.status])?;
        for decl in &concept.labels {
            label.execute(params![
                id,
                decl.label,
                decl.lang,
                decl.kind,
                decl.scope_note,
                if concept.from_pack { "pack" } else { "scheme" }
            ])?;
        }
    }
    let mut redirect = tx.prepare_cached(
        "INSERT INTO entity_redirects(old_entity_id, new_entity_id, kind, effective_year)
         VALUES(?1, ?2, ?3, ?4)",
    )?;
    // The registry already dropped redirects to unknown concepts and redirects that would
    // close a cycle; the table's own triggers remain the backstop.
    for concept in &registry.concepts {
        for decl in &concept.redirects {
            redirect.execute(params![
                concept.entity_id(),
                crate::concepts::entity_id(&concept.scheme_id, &decl.to),
                decl.kind,
                decl.effective_year
            ])?;
        }
    }
    tx.execute(
        "INSERT INTO metadata_state(key, value) VALUES('concept_hash', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [&registry.content_hash],
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use std::fs;

    fn setup(files: &[(&str, &str)]) -> (tempfile::TempDir, tempfile::TempDir, Vault, Index) {
        let vault_dir = tempfile::tempdir().unwrap();
        let schemas = vault_dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schemas).unwrap();
        fs::write(
            schemas.join("fixture.schema.json"),
            r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{}}"#,
        )
        .unwrap();
        for (path, text) in files {
            fs::write(vault_dir.path().join(path), text).unwrap();
        }
        let index_dir = tempfile::tempdir().unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
        let vault = Vault::open(vault_dir.path()).unwrap();
        index.sync(&vault).unwrap();
        (vault_dir, index_dir, vault, index)
    }

    fn count(index: &Index, sql: &str) -> i64 {
        index.conn.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    fn labels(index: &Index, path: &str) -> Vec<(String, String)> {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT l.label, l.kind FROM concept_labels l JOIN files f ON f.file_id = l.entity_id
                  WHERE f.path = ?1 ORDER BY l.kind, l.label",
            )
            .unwrap();
        stmt.query_map([path], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn a_note_is_an_entity_with_its_title_and_aliases_as_labels() {
        let (_v, _i, _vault, index) = setup(&[(
            "Alpha.md",
            "---\naliases: [Beta, Gamma]\n---\nBody ^anchor1\n\nOther\n",
        )]);
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='note'"
            ),
            1
        );
        assert_eq!(
            labels(&index, "Alpha.md"),
            [
                ("Beta".into(), "alt".into()),
                ("Gamma".into(), "alt".into()),
                ("Alpha".into(), "pref".into())
            ]
        );
        // Only the anchored block is an entity.
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='block'"
            ),
            1
        );
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM scope_schema_matches m JOIN files f ON f.file_id = m.scope_id
                  WHERE m.schema_id='fixture' AND f.path='Alpha.md'"
            ),
            1
        );
    }

    #[test]
    fn a_rewrite_replaces_derived_rows_and_keeps_the_note_entity_and_its_redirects() {
        let (vault_dir, _i, _vault, mut index) = setup(&[
            ("Alpha.md", "---\naliases: [Beta]\n---\nBody\n"),
            ("Group.md", "Other\n"),
        ]);
        index
            .conn
            .execute(
                "INSERT INTO entity_redirects(old_entity_id, new_entity_id, kind)
                 SELECT a.file_id, b.file_id, 'merged_into' FROM files a, files b
                  WHERE a.path='Alpha.md' AND b.path='Group.md'",
                [],
            )
            .unwrap();
        fs::write(
            vault_dir.path().join("Alpha.md"),
            "---\naliases: [Delta]\n---\nBody\n",
        )
        .unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(
            labels(&index, "Alpha.md"),
            [
                ("Delta".into(), "alt".into()),
                ("Alpha".into(), "pref".into())
            ]
        );
        assert_eq!(count(&index, "SELECT COUNT(*) FROM entity_redirects"), 1);
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='note'"
            ),
            2
        );
    }

    #[test]
    fn deleting_a_note_removes_its_entity_labels_redirects_and_schema_matches() {
        let (vault_dir, _i, _vault, mut index) =
            setup(&[("Alpha.md", "Body\n"), ("Group.md", "Other\n")]);
        index
            .conn
            .execute(
                "INSERT INTO entity_redirects(old_entity_id, new_entity_id, kind)
                 SELECT a.file_id, b.file_id, 'replaced_by' FROM files a, files b
                  WHERE a.path='Alpha.md' AND b.path='Group.md'",
                [],
            )
            .unwrap();
        fs::remove_file(vault_dir.path().join("Alpha.md")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(count(&index, "SELECT COUNT(*) FROM entity_redirects"), 0);
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='note'"
            ),
            1
        );
        assert_eq!(count(&index, "SELECT COUNT(*) FROM concept_labels"), 1);
        assert_eq!(
            count(&index, "SELECT COUNT(*) FROM scope_schema_matches"),
            1
        );
    }

    /// The live overlay tables are the contract's tables: same columns, types, defaults,
    /// keys and foreign keys, so the contract tests describe the live index.
    #[test]
    fn live_overlay_tables_match_the_contract_schema() {
        let contract = Connection::open_in_memory().unwrap();
        contract
            .execute_batch(include_str!("../../../../docs/contracts/schema.sql"))
            .unwrap();
        let live = Connection::open_in_memory().unwrap();
        live.execute_batch(super::super::sqlite_setup::SCHEMA)
            .unwrap();
        let shape = |conn: &Connection, table: &str| -> Vec<String> {
            let mut out = Vec::new();
            let mut stmt = conn
                .prepare(&format!("SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('{table}')"))
                .unwrap();
            out.extend(
                stmt.query_map([], |row| {
                    Ok(format!(
                        "col {:?} {:?} {:?} {:?} {:?}",
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, i64>(4)?
                    ))
                })
                .unwrap()
                .map(|row| row.unwrap()),
            );
            let mut stmt = conn
                .prepare(&format!("SELECT \"table\", \"from\", \"to\", on_delete FROM pragma_foreign_key_list('{table}') ORDER BY \"from\""))
                .unwrap();
            out.extend(
                stmt.query_map([], |row| {
                    Ok(format!(
                        "fk {:?} {:?} {:?} {:?}",
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?
                    ))
                })
                .unwrap()
                .map(|row| row.unwrap()),
            );
            let mut stmt = conn
                .prepare(&format!("SELECT sql FROM sqlite_schema WHERE tbl_name='{table}' AND type IN ('index','trigger') AND sql IS NOT NULL ORDER BY name"))
                .unwrap();
            out.extend(
                stmt.query_map([], |row| row.get::<_, String>(0))
                    .unwrap()
                    .map(|sql| {
                        format!(
                            "obj {}",
                            sql.unwrap()
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    }),
            );
            out
        };
        for table in [
            "entities",
            "entity_redirects",
            "schemes",
            "concept_labels",
            "cache_inferred_edges",
            "scope_schema_matches",
            "relation_edges",
            "assertion_qualifiers",
        ] {
            assert_eq!(shape(&live, table), shape(&contract, table), "{table}");
        }
    }

    fn write_decl(vault_dir: &tempfile::TempDir, path: &str, text: &str) {
        let full = vault_dir.path().join(".notes-app").join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }

    const CONCEPTS: &str = concat!(
        r#"{"id":"c1","labels":[{"label":"Field","scope_note":"algebra"}]}"#,
        "\n",
        r#"{"id":"c2","labels":[{"label":"Field","lang":"en","kind":"alt"}]}"#,
        "\n",
        r#"{"id":"c3","status":"merged","redirects":[{"to":"c1","kind":"merged_into"}]}"#,
        "\n"
    );

    #[test]
    fn declared_schemes_and_concepts_become_entities_labels_and_redirects() {
        let (vault_dir, _i, _vault, mut index) = setup(&[("Alpha.md", "Body\n")]);
        write_decl(&vault_dir, "schemes/alpha.json", r#"{"title":"Alpha"}"#);
        write_decl(&vault_dir, "concepts/alpha.ndjson", CONCEPTS);
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(count(&index, "SELECT COUNT(*) FROM schemes"), 1);
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='concept' AND scheme_id='alpha'"
            ),
            3
        );
        // The homonym label resolves to both concepts through the lookup index.
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(DISTINCT entity_id) FROM concept_labels WHERE label='Field' AND origin='scheme'"
            ),
            2
        );
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entity_redirects WHERE old_entity_id='concept:alpha:c3' AND new_entity_id='concept:alpha:c1' AND kind='merged_into'"
            ),
            1
        );
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_id='concept:alpha:c3' AND status='merged'"
            ),
            1
        );
    }

    #[test]
    fn changed_or_removed_declarations_replace_the_rows_and_note_edits_leave_them_alone() {
        let (vault_dir, _i, _vault, mut index) = setup(&[("Alpha.md", "Body\n")]);
        write_decl(&vault_dir, "schemes/alpha.json", r#"{"title":"Alpha"}"#);
        write_decl(&vault_dir, "concepts/alpha.ndjson", CONCEPTS);
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        fs::write(vault_dir.path().join("Alpha.md"), "Changed\n").unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(count(&index, "SELECT COUNT(*) FROM entity_redirects"), 1);

        write_decl(
            &vault_dir,
            "concepts/alpha.ndjson",
            r#"{"id":"c9","labels":[{"label":"Solo"}]}"#,
        );
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='concept'"
            ),
            1
        );
        assert_eq!(count(&index, "SELECT COUNT(*) FROM entity_redirects"), 0);

        fs::remove_dir_all(vault_dir.path().join(".notes-app/concepts")).unwrap();
        fs::remove_dir_all(vault_dir.path().join(".notes-app/schemes")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(count(&index, "SELECT COUNT(*) FROM schemes"), 0);
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='concept'"
            ),
            0
        );
        // The note's own rows are untouched by all of this.
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='note'"
            ),
            1
        );
    }

    #[test]
    fn an_invalid_concepts_file_is_reported_and_leaves_no_rows() {
        let (vault_dir, _i, _vault, mut index) = setup(&[("Alpha.md", "Body\n")]);
        write_decl(&vault_dir, "concepts/alpha.ndjson", "oops\n");
        let vault = Vault::open(vault_dir.path()).unwrap();
        index.sync(&vault).unwrap();
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='concept'"
            ),
            0
        );
        let reported = vault
            .diagnostics()
            .iter()
            .any(|d| matches!(d.kind, DiagnosticKind::InvalidConceptDeclaration));
        assert!(reported);
    }

    /// INV-OPEN-01: deleting every declared file still leaves a working notes index.
    #[test]
    fn a_vault_with_no_notes_app_folder_still_indexes_its_notes_and_nothing_ontological() {
        let vault_dir = tempfile::tempdir().unwrap();
        fs::write(
            vault_dir.path().join("Alpha.md"),
            "---\naliases: [Beta]\n---\n[[Group]]\n",
        )
        .unwrap();
        fs::write(vault_dir.path().join("Group.md"), "Other\n").unwrap();
        let index_dir = tempfile::tempdir().unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        for table in [
            "schemes",
            "entity_redirects",
            "cache_inferred_edges",
            "scope_schema_matches",
            "relation_edges",
            "assertion_qualifiers",
        ] {
            assert_eq!(
                count(&index, &format!("SELECT COUNT(*) FROM {table}")),
                0,
                "{table}"
            );
        }
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind <> 'note'"
            ),
            0
        );
        assert_eq!(count(&index, "SELECT COUNT(*) FROM entities"), 2);
        assert_eq!(count(&index, "SELECT COUNT(*) FROM concept_labels"), 3);
    }

    fn write_pack(packs: &tempfile::TempDir, pack: &str, path: &str, text: &str) {
        let full = packs.path().join(pack).join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }

    #[test]
    fn a_vocabulary_pack_fills_the_same_tables_with_origin_pack_and_follows_its_files() {
        let packs = tempfile::tempdir().unwrap();
        write_pack(&packs, "pk", "schemes/alpha.json", r#"{"title":"Alpha"}"#);
        write_pack(&packs, "pk", "concepts/alpha.ndjson", CONCEPTS);
        let (vault_dir, _i, _vault, mut index) = setup(&[("Alpha.md", "Body\n")]);
        index.set_vocab_dir(Some(packs.path().to_path_buf()));
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM schemes WHERE scheme_id='alpha' AND origin='pack' AND pack_id='pk'"
            ),
            1
        );
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(DISTINCT entity_id) FROM concept_labels WHERE label='Field' AND origin='pack'"
            ),
            2
        );
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entity_redirects WHERE old_entity_id='concept:alpha:c3'"
            ),
            1
        );
        // A change inside the pack replaces its rows; removing the pack removes them.
        write_pack(&packs, "pk", "concepts/alpha.ndjson", "{\"id\":\"c9\"}\n");
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='concept'"
            ),
            1
        );
        fs::remove_dir_all(packs.path().join("pk")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(count(&index, "SELECT COUNT(*) FROM schemes"), 0);
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='concept'"
            ),
            0
        );
    }

    #[test]
    fn the_vaults_own_scheme_wins_over_a_pack_and_the_clash_is_reported() {
        let packs = tempfile::tempdir().unwrap();
        write_pack(
            &packs,
            "pk",
            "schemes/alpha.json",
            r#"{"title":"Pack Alpha"}"#,
        );
        write_pack(&packs, "pk", "concepts/alpha.ndjson", CONCEPTS);
        write_pack(&packs, "pk", "schemes/beta.json", r#"{"title":"Beta"}"#);
        let (vault_dir, _i, _vault, mut index) = setup(&[("Alpha.md", "Body\n")]);
        write_decl(
            &vault_dir,
            "schemes/alpha.json",
            r#"{"title":"Vault Alpha"}"#,
        );
        write_decl(&vault_dir, "concepts/alpha.ndjson", "{\"id\":\"v1\"}\n");
        index.set_vocab_dir(Some(packs.path().to_path_buf()));
        let vault = Vault::open(vault_dir.path()).unwrap();
        index.sync(&vault).unwrap();
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM schemes WHERE scheme_id='alpha' AND origin='vault' AND title='Vault Alpha'"
            ),
            1
        );
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM schemes WHERE scheme_id='beta' AND origin='pack'"
            ),
            1
        );
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM entities WHERE entity_kind='concept'"
            ),
            1,
            "only the vault's own concept"
        );
        assert!(vault.diagnostics().iter().any(|d| matches!(
            d.kind,
            DiagnosticKind::InvalidConceptDeclaration
        ) && d.message.contains("already declared")));
    }

    #[test]
    fn a_link_valued_qualifier_can_name_a_pack_concept_and_deleting_the_pack_never_touches_notes() {
        let packs = tempfile::tempdir().unwrap();
        write_pack(&packs, "pk", "concepts/alpha.ndjson", "{\"id\":\"k1\"}\n");
        let notes = "- part:: [[B]]\n  - source:: [[alpha:k1]]\n";
        let (vault_dir, _i, _vault, mut index) = setup(&[("A.md", notes), ("B.md", "Body\n")]);
        let linked = |index: &Index| {
            count(
                index,
                "SELECT COUNT(*) FROM assertion_qualifiers WHERE target_entity_id = 'concept:alpha:k1'",
            )
        };
        fs::write(
            vault_dir.path().join(".notes-app/predicates.json"),
            r#"{"part":{}}"#,
        )
        .unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(
            count(&index, "SELECT COUNT(*) FROM assertion_qualifiers"),
            1
        );
        assert_eq!(linked(&index), 0);
        index.set_vocab_dir(Some(packs.path().to_path_buf()));
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(linked(&index), 1);
        fs::remove_dir_all(packs.path().join("pk")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(linked(&index), 0);
        assert_eq!(
            fs::read_to_string(vault_dir.path().join("A.md")).unwrap(),
            notes
        );
        // The packs never write assertion qualifiers.
        assert_eq!(
            count(
                &index,
                "SELECT COUNT(*) FROM assertion_qualifiers WHERE origin IN ('pack','catalog')"
            ),
            0
        );
    }
}
