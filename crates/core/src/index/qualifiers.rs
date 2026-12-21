//! Markdown-origin `assertion_qualifiers` (roadmap section 7 stage 3, O2; Rekey PR 4).
//!
//! A qualifier is a property written next to a relation, either on an indented child bullet
//! under the relation's line (`child_block`) or as an inline `[key:: value]` span in the same
//! block (`span`). Each is attached by the relation's ordinal-free `assertion_key`
//! (INV-ANCHOR-01), computed by `index_keys::assign_keys`.
//!
//! Only these Markdown origins are written. `catalog` and `pack` qualifiers stay behind the
//! Dual-Authority Gate: this module neither writes nor deletes them.

use std::collections::BTreeMap;

use rusqlite::{Transaction, params};

use crate::Vault;
use crate::index_keys::{AssertedRelation, assign_keys};

/// Diagnostic code for a duplicate relation that has no `^anchor` (roadmap section 7, `Make portable`).
pub(super) const MAKE_PORTABLE_CODE: &str = "make_portable_suggested";

struct Edge {
    edge_id: i64,
    predicate: String,
    source_path: String,
    source_file_id: String,
    target: String,
    anchor: Option<String>,
    byte_start: Option<i64>,
    byte_end: Option<i64>,
}

struct Qualifier {
    origin: &'static str,
    key: String,
    value_type: String,
    value_text: Option<String>,
    value_num: Option<f64>,
    value_int: Option<i64>,
    byte_start: Option<i64>,
    byte_end: Option<i64>,
    /// For a `link` value: the entity it names, when it resolves.
    target_entity_id: Option<String>,
}

/// Rebuilds the Markdown-origin qualifiers from the stored relation edges and the properties
/// beside them. Rows with another origin are left alone.
pub(super) fn refresh_qualifiers(tx: &Transaction<'_>, vault: &Vault) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM assertion_qualifiers WHERE origin IN ('span', 'child_block')",
        [],
    )?;
    tx.execute(
        "DELETE FROM diagnostics WHERE source_tag = 'metadata' AND code = ?1",
        [MAKE_PORTABLE_CODE],
    )?;
    let edges = {
        let mut stmt = tx.prepare_cached(
            "SELECT e.edge_id, e.predicate, e.source_path, f.file_id,
                    COALESCE(tf.file_id, e.target_text), b.anchor, e.byte_start, e.byte_end
               FROM relation_edge_sources e
               JOIN files f ON f.path = e.source_path
               LEFT JOIN files tf ON tf.path = e.target_path
               JOIN blocks b ON b.block_id = e.block_id
              WHERE e.origin = 'authored'
              ORDER BY e.source_path, e.byte_start, e.edge_id",
        )?;
        stmt.query_map([], |row| {
            Ok(Edge {
                edge_id: row.get(0)?,
                predicate: row.get(1)?,
                source_path: row.get(2)?,
                source_file_id: row.get(3)?,
                target: row.get(4)?,
                anchor: row.get(5)?,
                byte_start: row.get(6)?,
                byte_end: row.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut keys: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
    let mut by_edge: BTreeMap<i64, Vec<Qualifier>> = BTreeMap::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT e.edge_id, 'child_block', p.key, p.value_type, p.value_text, p.value_num, p.value_int, p.byte_start, p.byte_end, p.property_id, p.value_json
               FROM relation_edge_sources e
               JOIN blocks c ON c.parent_id = e.block_id
               JOIN properties p ON p.block_id = c.block_id
              WHERE e.origin = 'authored' AND e.block_id IS NOT NULL
                AND p.origin IN ('line', 'span') AND p.conflict = 0
             UNION ALL
             SELECT e.edge_id, 'span', p.key, p.value_type, p.value_text, p.value_num, p.value_int, p.byte_start, p.byte_end, p.property_id, p.value_json
               FROM relation_edge_sources e
               JOIN properties p ON p.block_id = e.block_id
              WHERE e.origin = 'authored' AND e.block_id IS NOT NULL
                AND p.origin = 'span' AND p.conflict = 0
                AND p.key NOT IN (SELECT r.predicate FROM relation_edge_sources r WHERE r.block_id = e.block_id)
             ORDER BY 1, 10",
        )?;
        let mut links = LinkResolver::new(tx, vault)?;
        let rows = stmt.query_map([], |row| {
            let value_type: String = row.get(3)?;
            let value_text: Option<String> = row.get(4)?;
            let value_json: Option<String> = row.get(10)?;
            Ok((
                row.get::<_, i64>(0)?,
                Qualifier {
                    target_entity_id: (value_type == "link")
                        .then(|| links.resolve(value_text.clone(), value_json))
                        .flatten(),
                    origin: match row.get::<_, String>(1)?.as_str() {
                        "child_block" => "child_block",
                        _ => "span",
                    },
                    key: row.get(2)?,
                    value_type,
                    value_text,
                    value_num: row.get(5)?,
                    value_int: row.get(6)?,
                    byte_start: row.get(7)?,
                    byte_end: row.get(8)?,
                },
            ))
        })?;
        for row in rows {
            let (edge_id, qualifier) = row?;
            by_edge.entry(edge_id).or_default().push(qualifier);
        }
    }
    // Keys are assigned per note, in source order, so duplicates rank by content.
    let mut insert = tx.prepare_cached(
        "INSERT INTO assertion_qualifiers(assertion_key, edge_id, key, value_text, value_num, value_int, value_type, target_entity_id, origin, byte_start, byte_end)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    let mut suggest = tx.prepare_cached(
        "INSERT INTO diagnostics(file_id, code, severity, message, source_tag, key, byte_start, byte_end)
         VALUES(?1, ?2, 'info', ?3, 'metadata', ?4, ?5, ?6)",
    )?;
    let mut start = 0;
    while start < edges.len() {
        let end = edges[start..]
            .iter()
            .position(|edge| edge.source_path != edges[start].source_path)
            .map_or(edges.len(), |offset| start + offset);
        let note = &edges[start..end];
        let relations: Vec<AssertedRelation> = note
            .iter()
            .map(|edge| AssertedRelation {
                // The note, not the block: the same relation written in two blocks must not
                // share a key, and a block id is not durable without a catalog.
                source_scope_id: edge.source_file_id.clone(),
                source_entity_id: edge.source_file_id.clone(),
                predicate: edge.predicate.clone(),
                target_canonical_id: edge.target.clone(),
                anchor: edge.anchor.clone(),
                content: relation_content(edge, by_edge.get(&edge.edge_id)),
            })
            .collect();
        for (edge, key) in note.iter().zip(assign_keys(&relations)) {
            keys.insert(edge.edge_id, key.key.clone());
            if key.suggest_portable_anchor {
                suggest.execute(params![
                    edge.source_file_id,
                    MAKE_PORTABLE_CODE,
                    format!(
                        "'{}:: {}' is written more than once in this note without a ^anchor. Use Make portable to give each an anchor before attaching catalog-backed qualifiers to them.",
                        edge.predicate, edge.target
                    ),
                    edge.predicate,
                    edge.byte_start,
                    edge.byte_end
                ])?;
            }
            for q in by_edge.get(&edge.edge_id).into_iter().flatten() {
                insert.execute(params![
                    key.key,
                    edge.edge_id,
                    q.key,
                    q.value_text,
                    q.value_num,
                    q.value_int,
                    q.value_type,
                    q.target_entity_id,
                    q.origin,
                    q.byte_start,
                    q.byte_end
                ])?;
            }
        }
        start = end;
    }
    assign_remaining_keys(tx, &keys)?;
    let mut set_key =
        tx.prepare_cached("UPDATE relation_edge_sources SET assertion_key=?1 WHERE edge_id=?2")?;
    for (edge_id, key) in &keys {
        set_key.execute(params![key, edge_id])?;
    }
    Ok(())
}

/// Resolves a link-valued qualifier to an entity (docs/adr/A004): a note by the same resolver
/// relations use, or the anchored block after `#^`, or else a declared concept written as
/// `scheme:id`. Anything else stays unresolved, which is NULL, never a guess.
struct LinkResolver<'a> {
    tx: &'a Transaction<'a>,
    vault: &'a Vault,
    file_ids: std::collections::HashMap<String, String>,
}

impl<'a> LinkResolver<'a> {
    fn new(tx: &'a Transaction<'a>, vault: &'a Vault) -> rusqlite::Result<Self> {
        let mut stmt = tx.prepare_cached("SELECT path, file_id FROM files")?;
        let file_ids = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            tx,
            vault,
            file_ids,
        })
    }

    fn resolve(&mut self, text: Option<String>, json: Option<String>) -> Option<String> {
        let value = super::relation_cache::relation_property_value("link", text, json)?;
        let raw = super::view_rows::relation_link_targets(&value)
            .into_iter()
            .next()?;
        let (name, fragment) = raw.split_once('#').unwrap_or((raw.as_str(), ""));
        let note = self
            .vault
            .resolve_link(&crate::markdown::link_name(
                name,
                crate::markdown::LinkKind::Wikilink,
            ))
            .filter(|entry| entry.kind == crate::vault::EntryKind::Note)
            .and_then(|entry| self.file_ids.get(&entry.path))
            .cloned();
        if let Some(file_id) = note {
            if let Some(anchor) = fragment.strip_prefix('^') {
                let block: Option<String> = self
                    .tx
                    .query_row(
                        "SELECT block_id FROM blocks WHERE file_id = ?1 AND anchor = ?2 COLLATE NOCASE
                          ORDER BY byte_start LIMIT 1",
                        params![file_id, anchor],
                        |row| row.get(0),
                    )
                    .ok();
                if block.is_some() {
                    return block;
                }
            }
            return Some(file_id);
        }
        let (scheme, id) = name.split_once(':')?;
        let entity = crate::concepts::entity_id(scheme.trim(), id.trim());
        self.tx
            .query_row(
                "SELECT entity_id FROM entities WHERE entity_id = ?1",
                [&entity],
                |row| row.get(0),
            )
            .ok()
    }
}

/// Keys for the edges the qualifier pass does not cover (front matter edges, promoted edges).
/// A promoted edge written in the same block as an authored edge with the same predicate and
/// target is the same assertion and reuses its key. Every other edge is keyed per note with
/// the same conventions as the qualifier pass, so no key contains a sibling ordinal.
fn assign_remaining_keys(
    tx: &Transaction<'_>,
    keys: &std::collections::HashMap<i64, String>,
) -> rusqlite::Result<()> {
    struct Row {
        edge_id: i64,
        source_file_id: String,
        predicate: String,
        target: String,
        block_id: Option<String>,
        anchor: Option<String>,
        origin: String,
    }
    let rows = {
        let mut stmt = tx.prepare_cached(
            "SELECT e.edge_id, e.source_file_id, e.predicate, COALESCE(tf.file_id, e.target_text),
                    e.block_id, b.anchor, e.origin
               FROM relation_edge_sources e
               LEFT JOIN files tf ON tf.path = e.target_path
               LEFT JOIN blocks b ON b.block_id = e.block_id
              ORDER BY e.source_path, e.byte_start, e.edge_id",
        )?;
        stmt.query_map([], |row| {
            Ok(Row {
                edge_id: row.get(0)?,
                source_file_id: row.get(1)?,
                predicate: row.get(2)?,
                target: row.get(3)?,
                block_id: row.get(4)?,
                anchor: row.get(5)?,
                origin: row.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut authored_in_block: std::collections::HashMap<(String, String, String, String), &str> =
        std::collections::HashMap::new();
    for row in &rows {
        if let (Some(block), Some(key)) = (&row.block_id, keys.get(&row.edge_id)) {
            authored_in_block.insert(
                (
                    row.source_file_id.clone(),
                    row.predicate.clone(),
                    row.target.clone(),
                    block.clone(),
                ),
                key,
            );
        }
    }
    let mut update =
        tx.prepare_cached("UPDATE relation_edge_sources SET assertion_key=?1 WHERE edge_id=?2")?;
    let rest = rows
        .iter()
        .filter(|row| !keys.contains_key(&row.edge_id))
        .collect::<Vec<_>>();
    let mut start = 0;
    while start < rest.len() {
        let end = start
            + rest[start..]
                .iter()
                .take_while(|row| row.source_file_id == rest[start].source_file_id)
                .count();
        let note = &rest[start..end];
        let mut pending = Vec::new();
        for row in note {
            let twin = row.block_id.as_ref().and_then(|block| {
                authored_in_block.get(&(
                    row.source_file_id.clone(),
                    row.predicate.clone(),
                    row.target.clone(),
                    block.clone(),
                ))
            });
            if row.origin == "promoted"
                && let Some(key) = twin
            {
                update.execute(params![key, row.edge_id])?;
            } else {
                pending.push(*row);
            }
        }
        let relations = pending
            .iter()
            .map(|row| AssertedRelation {
                source_scope_id: row.source_file_id.clone(),
                source_entity_id: row.source_file_id.clone(),
                predicate: row.predicate.clone(),
                target_canonical_id: row.target.clone(),
                anchor: row.anchor.clone(),
                content: format!("{}:: {}", row.predicate, row.target),
            })
            .collect::<Vec<_>>();
        for (row, key) in pending.iter().zip(assign_keys(&relations)) {
            update.execute(params![key.key, row.edge_id])?;
        }
        start = end;
    }
    Ok(())
}

/// The relation's own text plus its qualifiers, as written, so duplicates that differ only in
/// their qualifiers get different keys.
fn relation_content(edge: &Edge, qualifiers: Option<&Vec<Qualifier>>) -> String {
    let mut content = format!("{}:: {}", edge.predicate, edge.target);
    for q in qualifiers.into_iter().flatten() {
        let value = q
            .value_text
            .clone()
            .or_else(|| q.value_int.map(|v| v.to_string()))
            .or_else(|| q.value_num.map(|v| v.to_string()))
            .unwrap_or_default();
        content.push_str(&format!("\n{}:: {value}", q.key));
    }
    content
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use std::fs;

    fn setup(notes: &[(&str, &str)]) -> (tempfile::TempDir, tempfile::TempDir, Index) {
        let vault_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(vault_dir.path().join(".notes-app")).unwrap();
        fs::write(
            vault_dir.path().join(".notes-app/predicates.json"),
            r#"{"part":{}}"#,
        )
        .unwrap();
        for (path, text) in notes {
            fs::write(vault_dir.path().join(path), text).unwrap();
        }
        let index_dir = tempfile::tempdir().unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        (vault_dir, index_dir, index)
    }

    fn resync(vault_dir: &tempfile::TempDir, index: &mut Index) {
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
    }

    /// `(key, value_text, origin, assertion_key)` for the qualifiers of one note, by key.
    fn rows(index: &Index, path: &str) -> Vec<(String, String, String, String)> {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT q.key, COALESCE(q.value_text, ''), q.origin, q.assertion_key
                   FROM assertion_qualifiers q
                   JOIN relation_edge_sources e ON e.edge_id = q.edge_id
                  WHERE e.source_path = ?1 ORDER BY q.key, q.value_text",
            )
            .unwrap();
        stmt.query_map([path], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    }

    const NOTE: &str = "- part:: [[B]]\n  - conditions:: wet\n  - source:: alpha\n";

    #[test]
    fn child_bullets_under_a_relation_become_qualifiers_with_byte_spans() {
        let (_v, _i, index) = setup(&[("A.md", NOTE), ("B.md", "Body\n")]);
        let got = rows(&index, "A.md");
        assert_eq!(
            got.iter()
                .map(|r| (r.0.as_str(), r.1.as_str(), r.2.as_str()))
                .collect::<Vec<_>>(),
            [
                ("conditions", "wet", "child_block"),
                ("source", "alpha", "child_block")
            ]
        );
        assert_eq!(got[0].3, got[1].3, "both qualify the same assertion");
        let spans: i64 = index
            .conn
            .query_row(
                "SELECT COUNT(*) FROM assertion_qualifiers WHERE byte_start IS NOT NULL AND byte_end > byte_start",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(spans, 2);
    }

    #[test]
    fn the_assertion_key_survives_text_inserted_above_and_a_reorder() {
        let (vault_dir, _i, mut index) = setup(&[("A.md", NOTE), ("B.md", "Body\n")]);
        let before = rows(&index, "A.md")[0].3.clone();
        fs::write(
            vault_dir.path().join("A.md"),
            format!("Intro line\n\n- other:: x\n{NOTE}"),
        )
        .unwrap();
        resync(&vault_dir, &mut index);
        assert_eq!(rows(&index, "A.md")[0].3, before);
    }

    #[test]
    fn duplicate_relations_get_distinct_keys_that_do_not_depend_on_position() {
        let two = "- part:: [[B]]\n  - conditions:: wet\n- part:: [[B]]\n  - conditions:: dry\n";
        let (vault_dir, _i, mut index) = setup(&[("A.md", two), ("B.md", "Body\n")]);
        let key_of = |index: &Index, value: &str| {
            rows(index, "A.md")
                .into_iter()
                .find(|r| r.1 == value)
                .unwrap()
                .3
        };
        let (wet, dry) = (key_of(&index, "wet"), key_of(&index, "dry"));
        assert_ne!(wet, dry);
        // Swap the two and add a line above: each key still follows its own content.
        fs::write(
            vault_dir.path().join("A.md"),
            "Top\n\n- part:: [[B]]\n  - conditions:: dry\n- part:: [[B]]\n  - conditions:: wet\n",
        )
        .unwrap();
        resync(&vault_dir, &mut index);
        assert_eq!(key_of(&index, "wet"), wet);
        assert_eq!(key_of(&index, "dry"), dry);
    }

    #[test]
    fn catalog_qualifiers_are_never_written_or_removed_by_the_indexer() {
        let (vault_dir, _i, mut index) = setup(&[("A.md", NOTE), ("B.md", "Body\n")]);
        index
            .conn
            .execute(
                "INSERT INTO assertion_qualifiers(assertion_key, edge_id, key, value_text, value_type, origin)
                 VALUES('k', NULL, 'note', 'kept', 'text', 'catalog')",
                [],
            )
            .unwrap();
        fs::write(
            vault_dir.path().join("A.md"),
            "- part:: [[B]]\n  - conditions:: changed\n",
        )
        .unwrap();
        resync(&vault_dir, &mut index);
        let catalog: i64 = index
            .conn
            .query_row(
                "SELECT COUNT(*) FROM assertion_qualifiers WHERE origin = 'catalog'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(catalog, 1);
        let written: i64 = index
            .conn
            .query_row(
                "SELECT COUNT(*) FROM assertion_qualifiers WHERE origin IN ('catalog', 'pack') AND assertion_key <> 'k'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(written, 0);
        assert_eq!(rows(&index, "A.md").len(), 1);
        assert_eq!(rows(&index, "A.md")[0].1, "changed");
    }

    #[test]
    fn deleting_the_note_removes_its_qualifiers() {
        let (vault_dir, _i, mut index) = setup(&[("A.md", NOTE), ("B.md", "Body\n")]);
        fs::remove_file(vault_dir.path().join("A.md")).unwrap();
        resync(&vault_dir, &mut index);
        let left: i64 = index
            .conn
            .query_row("SELECT COUNT(*) FROM assertion_qualifiers", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn the_live_table_keeps_the_contract_checks_for_catalog_rows() {
        let (_v, _i, index) = setup(&[("A.md", NOTE), ("B.md", "Body\n")]);
        let edge: i64 = index
            .conn
            .query_row(
                "SELECT edge_id FROM relation_edge_sources LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let insert = |edge: Option<i64>, origin: &str| {
            index.conn.execute(
                "INSERT INTO assertion_qualifiers(assertion_key, edge_id, key, value_type, origin)
                 VALUES('k2', ?1, 'k', 'text', ?2)",
                rusqlite::params![edge, origin],
            )
        };
        assert!(insert(Some(edge), "catalog").is_err());
        assert!(insert(Some(edge), "pack").is_err());
        assert!(insert(None, "child_block").is_err());
        assert!(insert(None, "catalog").is_ok());
    }

    #[test]
    fn an_inline_span_in_the_relations_block_qualifies_it() {
        let (_v, _i, index) = setup(&[
            ("A.md", "- [part:: [[B]]] [when:: 2020]\n"),
            ("B.md", "Body\n"),
        ]);
        let got = rows(&index, "A.md");
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].0.as_str(), got[0].2.as_str()), ("when", "span"));
    }

    fn targets(index: &Index) -> Vec<(String, Option<String>)> {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT key, target_entity_id FROM assertion_qualifiers WHERE value_type = 'link' ORDER BY key",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    }

    fn file_id(index: &Index, path: &str) -> String {
        index
            .conn
            .query_row("SELECT file_id FROM files WHERE path = ?1", [path], |r| {
                r.get(0)
            })
            .unwrap()
    }

    #[test]
    fn a_link_valued_qualifier_resolves_to_the_note_it_names_and_is_null_when_it_does_not() {
        let (vault_dir, _i, mut index) = setup(&[
            (
                "A.md",
                "- part:: [[B]]\n  - source:: [[C]]\n  - gone:: [[Nowhere]]\n  - plain:: text\n",
            ),
            ("B.md", "Body\n"),
            ("C.md", "Body\n"),
        ]);
        let c = file_id(&index, "C.md");
        assert_eq!(
            targets(&index),
            [("gone".to_string(), None), ("source".to_string(), Some(c))]
        );
        // The note appears later: the qualifier is picked up without A.md changing.
        fs::write(vault_dir.path().join("Nowhere.md"), "Body\n").unwrap();
        resync(&vault_dir, &mut index);
        let nowhere = file_id(&index, "Nowhere.md");
        assert_eq!(targets(&index)[0], ("gone".to_string(), Some(nowhere)));
        // And it clears when the note is deleted.
        fs::remove_file(vault_dir.path().join("Nowhere.md")).unwrap();
        resync(&vault_dir, &mut index);
        assert_eq!(targets(&index)[0], ("gone".to_string(), None));
    }

    #[test]
    fn a_link_to_an_anchored_block_resolves_to_the_block_entity() {
        let (_v, _i, index) = setup(&[
            (
                "A.md",
                "- part:: [[B]]\n  - source:: [[C#^k1]]\n  - other:: [[C#^missing]]\n",
            ),
            ("B.md", "Body\n"),
            ("C.md", "A claim ^k1\n"),
        ]);
        let block: String = index
            .conn
            .query_row("SELECT block_id FROM blocks WHERE anchor = 'k1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        // An anchor that does not exist falls back to the note; an existing one names the block.
        assert_eq!(
            targets(&index),
            [
                ("other".to_string(), Some(file_id(&index, "C.md"))),
                ("source".to_string(), Some(block)),
            ]
        );
    }

    #[test]
    fn a_link_to_a_declared_concept_resolves_to_the_concept_and_follows_its_declaration() {
        let (vault_dir, _i, mut index) = setup(&[
            ("A.md", "- part:: [[B]]\n  - source:: [[sch:k1]]\n"),
            ("B.md", "Body\n"),
        ]);
        assert_eq!(targets(&index), [("source".to_string(), None)]);
        let notes_app = vault_dir.path().join(".notes-app");
        fs::create_dir_all(notes_app.join("schemes")).unwrap();
        fs::create_dir_all(notes_app.join("concepts")).unwrap();
        fs::write(notes_app.join("schemes/sch.json"), r#"{"title":"Sch"}"#).unwrap();
        fs::write(notes_app.join("concepts/sch.ndjson"), "{\"id\":\"k1\"}\n").unwrap();
        resync(&vault_dir, &mut index);
        assert_eq!(
            targets(&index),
            [("source".to_string(), Some("concept:sch:k1".to_string()))]
        );
        fs::remove_file(notes_app.join("concepts/sch.ndjson")).unwrap();
        resync(&vault_dir, &mut index);
        assert_eq!(targets(&index), [("source".to_string(), None)]);
    }

    fn suggestions(index: &Index) -> Vec<(String, String, Option<i64>)> {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT f.path, d.key, d.byte_start FROM diagnostics d JOIN files f ON f.file_id = d.file_id
                  WHERE d.code = 'make_portable_suggested' ORDER BY f.path, d.byte_start",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    }

    #[test]
    fn duplicate_relations_without_an_anchor_suggest_make_portable_and_anchored_or_unique_ones_do_not()
     {
        let dup = "- part:: [[B]]\n  - conditions:: wet\n- part:: [[B]]\n  - conditions:: dry\n";
        let (vault_dir, _i, mut index) = setup(&[
            ("A.md", dup),
            ("C.md", "- part:: [[B]]\n"),
            ("B.md", "Body\n"),
        ]);
        let got = suggestions(&index);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(
            got.iter()
                .all(|(path, key, start)| path == "A.md" && key == "part" && start.is_some())
        );
        // Anchoring each copy removes the suggestion for that note.
        fs::write(
            vault_dir.path().join("A.md"),
            "- part:: [[B]] ^one\n  - conditions:: wet\n- part:: [[B]] ^two\n  - conditions:: dry\n",
        )
        .unwrap();
        resync(&vault_dir, &mut index);
        assert_eq!(suggestions(&index), []);
        // Deleting the duplicate note also clears it.
        fs::write(vault_dir.path().join("A.md"), dup).unwrap();
        resync(&vault_dir, &mut index);
        assert_eq!(suggestions(&index).len(), 2);
        fs::remove_file(vault_dir.path().join("A.md")).unwrap();
        resync(&vault_dir, &mut index);
        assert_eq!(suggestions(&index), []);
    }

    #[test]
    fn the_make_portable_diagnostic_never_blocks_the_save_or_changes_the_note() {
        let dup = "- part:: [[B]]\n- part:: [[B]]\n";
        let (vault_dir, _i, index) = setup(&[("A.md", dup), ("B.md", "Body\n")]);
        assert_eq!(suggestions(&index).len(), 2);
        assert_eq!(
            fs::read_to_string(vault_dir.path().join("A.md")).unwrap(),
            dup
        );
    }
}
