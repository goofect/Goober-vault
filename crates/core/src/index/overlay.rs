//! Ontology overlay rows derived from notes (roadmap section 9 part 4, Rekey PR 4).
//!
//! A note is its own `note` entity, an anchored block is a `block` entity, and a note's
//! title and `aliases` are its labels. Nothing here names a note type, a property or a
//! predicate. `entities.file_id` and `scope_schema_matches` cascade with the note, so a
//! deleted note leaves nothing behind; a rewrite keeps the note entity (and with it any
//! redirect that points at it) and replaces only the rows it derives.

use rusqlite::{Transaction, params};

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
        ] {
            assert_eq!(shape(&live, table), shape(&contract, table), "{table}");
        }
    }
}
