//! What `[[name:: target]]` links add to the relation graph (REQ-ONT-35).

use super::relation_cache::PendingEdge;
use super::*;

/// The edges the body's typed links state. One in front matter is read from its property.
pub(super) fn body_edges(
    tx: &Transaction<'_>,
    vault: &Vault,
    full_rebuild: bool,
) -> Result<Vec<PendingEdge>> {
    let link_filter = if full_rebuild {
        ""
    } else {
        "AND f.path IN (SELECT path FROM relation_dirty_paths)"
    };
    let mut stmt = tx.prepare_cached(&format!(
        "SELECT l.relation,f.file_id,l.target_raw,l.source_block_id,l.byte_start,l.byte_end
           FROM links l JOIN files f ON f.file_id=l.source_file_id
          WHERE l.relation IS NOT NULL {link_filter}
          ORDER BY f.path,l.link_id"
    ))?;
    let mut edges = stmt
        .query_map([], |row| {
            Ok(PendingEdge {
                predicate: row.get(0)?,
                source_file_id: row.get(1)?,
                target_path: None,
                target_text: row.get(2)?,
                origin: "authored",
                block_id: row.get(3)?,
                byte_start: row.get(4)?,
                byte_end: row.get(5)?,
                promoted_span: None,
                typed: true,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for edge in &mut edges {
        edge.target_path = vault
            .resolve_link(&link_name(&edge.target_text, LinkKind::Wikilink))
            .filter(|entry| entry.kind == EntryKind::Note)
            .map(|entry| entry.path.clone());
    }
    Ok(edges)
}

/// `(source path, relation, target)` of each typed link, which formulas and views read as
/// a property of the source, as they do a promoted link.
pub(super) fn source_values(conn: &Connection) -> Result<Vec<(String, String, String)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT s.path,e.predicate,COALESCE(t.path,u.target_path)
           FROM relation_edges e JOIN files s ON s.file_id=e.source_file_id
           LEFT JOIN files t ON t.file_id=e.target_file_id
           LEFT JOIN relation_edge_unavailable_targets u ON u.edge_id=e.edge_id
          WHERE e.typed=1 AND COALESCE(t.path,u.target_path) IS NOT NULL",
    )?;
    Ok(stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}
