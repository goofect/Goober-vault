//! Relation caches, link diagnostics and shape-condition diagnostics.

use super::*;

pub(crate) fn local_today() -> String {
    chrono::Local::now().date_naive().to_string()
}

pub(super) fn relation_property_value(
    value_type: &str,
    text: Option<String>,
    json: Option<String>,
) -> Option<Value> {
    match PropertyType::parse(value_type)? {
        PropertyType::List | PropertyType::Link | PropertyType::Enum => json
            .as_deref()
            .and_then(|value| serde_json::from_str(value).ok())
            .or_else(|| text.map(Value::String)),
        PropertyType::Number => text
            .as_deref()
            .and_then(|value| value.parse::<f64>().ok())
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number),
        PropertyType::Boolean => text
            .as_deref()
            .and_then(|value| value.parse::<bool>().ok())
            .map(Value::Bool),
        PropertyType::Text if text.is_none() => json
            .as_deref()
            .and_then(|value| serde_json::from_str(value).ok()),
        _ => text.map(Value::String),
    }
}

pub(super) fn effective_property_values_for_block(
    conn: &Connection,
    block_id: &str,
) -> rusqlite::Result<BTreeMap<String, FormulaValue>> {
    let mut values = BTreeMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT key,value_type,value_text,COALESCE(value_num,value_int),value_json,has_conflict
           FROM effective_properties WHERE scope_id=?1",
    )?;
    let rows = stmt.query_map([block_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            get_number(row, 3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, bool>(5)?,
        ))
    })?;
    for row in rows {
        let (key, value_type, text, number, json, conflicted) = row?;
        if !conflicted {
            let value = match PropertyType::parse(&value_type) {
                Some(PropertyType::Number) => number.map(Value::from),
                _ => relation_property_value(&value_type, text, json),
            }
            .unwrap_or(Value::Null);
            values.insert(key, FormulaValue::from_json(&value));
        }
    }
    Ok(values)
}

/// Notes within `max_depth` hops of `seeds` over one predicate, following edges both ways.
/// Notes are named by node: a file_id, or the path of a note the index never read.
/// `edge_table` is `relation_edges` for the edges as they are now, or `cache_relation_edges` for
/// the edges as the last refresh left them. A rewritten note's block scopes are deleted, and
/// their edges with them, before the refresh runs, so the old neighbours are read from the cache.
pub(super) fn relation_neighborhood(
    tx: &Transaction<'_>,
    edge_table: EdgeTable,
    predicate: &str,
    seeds: &HashSet<String>,
    max_depth: usize,
) -> Result<HashSet<String>> {
    let mut depths = HashMap::<String, usize>::new();
    let mut queue = VecDeque::new();
    for seed in seeds {
        depths.insert(seed.clone(), 0);
        queue.push_back(seed.clone());
    }
    let mut stmt = tx.prepare_cached(match edge_table {
        EdgeTable::Live => {
            "SELECT target_node FROM relation_edges_expanded
               WHERE predicate=?1 AND source_node=?2 AND target_node IS NOT NULL
             UNION
             SELECT source_node FROM relation_edges_expanded
               WHERE predicate=?1 AND target_node=?2"
        }
        EdgeTable::Cached => {
            "SELECT target_node FROM cache_relation_edges
               WHERE predicate=?1 AND source_node=?2 AND target_node IS NOT NULL
             UNION
             SELECT source_node FROM cache_relation_edges
               WHERE predicate=?1 AND target_node=?2"
        }
    })?;
    while let Some(path) = queue.pop_front() {
        let depth = depths[&path];
        if depth >= max_depth {
            continue;
        }
        let neighbors = stmt
            .query_map(params![predicate, path], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for neighbor in neighbors {
            if depths.get(&neighbor).is_some_and(|seen| *seen <= depth + 1) {
                continue;
            }
            depths.insert(neighbor.clone(), depth + 1);
            queue.push_back(neighbor);
        }
    }
    Ok(depths.into_keys().collect())
}

/// Which relation edges a neighbourhood walk reads.
#[derive(Clone, Copy)]
pub(super) enum EdgeTable {
    /// The edges as they are now.
    Live,
    /// The edges the last refresh cached.
    Cached,
}

pub(super) fn relation_affected_nodes(
    tx: &Transaction<'_>,
    edge_table: EdgeTable,
    seeds: &HashSet<String>,
) -> Result<HashSet<String>> {
    let predicates = {
        let mut stmt = tx.prepare_cached("SELECT name,max_depth FROM predicate_rules")?;
        stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut affected = seeds.clone();
    for (predicate, max_depth) in predicates {
        affected.extend(relation_neighborhood(
            tx, edge_table, &predicate, seeds, max_depth,
        )?);
    }
    Ok(affected)
}

pub(super) fn relation_closure_from_source(
    tx: &Transaction<'_>,
    predicate: &str,
    source: &str,
    max_depth: usize,
) -> Result<Vec<(String, usize)>> {
    let mut depths = HashMap::<String, usize>::new();
    let mut queue = VecDeque::new();
    queue.push_back(source.to_string());
    let mut stmt = tx.prepare_cached(
        "SELECT target_node FROM relation_edges_expanded
           WHERE predicate=?1 AND source_node=?2 AND target_node IS NOT NULL",
    )?;
    while let Some(path) = queue.pop_front() {
        let depth = depths.get(&path).copied().unwrap_or(0);
        if depth >= max_depth {
            continue;
        }
        let targets = stmt
            .query_map(params![predicate, path], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for target in targets {
            let next_depth = depth + 1;
            if depths.get(&target).is_some_and(|seen| *seen <= next_depth) {
                continue;
            }
            depths.insert(target.clone(), next_depth);
            queue.push_back(target);
        }
    }
    Ok(depths
        .into_iter()
        .filter(|(target, _)| target != source)
        .collect())
}

pub(super) fn refresh_relation_caches(
    tx: &Transaction<'_>,
    vault: &Vault,
    declared: &crate::predicates::PredicateRegistry,
    dirty_paths: Option<&HashSet<String>>,
) -> Result<()> {
    let full_rebuild = dirty_paths.is_none();
    if !full_rebuild && dirty_paths.is_some_and(HashSet::is_empty) {
        return Ok(());
    }
    if declared.definitions.is_empty() {
        // Typed links are relations without any declaration. A leftover edge or cached edge
        // also needs the refresh, or removing the last link would leave a stale copy.
        let has_relations: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM relation_edges)
                 OR EXISTS(SELECT 1 FROM cache_relation_edges)
                 OR EXISTS(SELECT 1 FROM links WHERE relation IS NOT NULL)
                 OR EXISTS(SELECT 1 FROM field_rules
                            WHERE mirror IS NOT NULL OR relation=1)
                 OR EXISTS(SELECT 1 FROM properties
                            WHERE value_type='link'
                               OR (value_type='list' AND instr(value_json,'[[')>0))",
            [],
            |row| row.get(0),
        )?;
        if !has_relations {
            if full_rebuild {
                tx.execute_batch(
                    "DELETE FROM cache_relation_edges;
                     DELETE FROM cache_relation_closure;
                     DELETE FROM cache_promoted_edges;
                     DELETE FROM relation_edges;
                     DELETE FROM predicate_rules;",
                )?;
            }
            return Ok(());
        }
    }
    let note_count: i64 = tx.query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))?;
    let all_notes_dirty =
        dirty_paths.is_some_and(|paths| !paths.is_empty() && paths.len() as i64 >= note_count);
    // The rewritten notes. A removed or new one forces a full rebuild, so each has its row.
    let dirty_nodes = match dirty_paths {
        Some(paths) => {
            let mut stmt = tx.prepare_cached("SELECT file_id FROM files WHERE path=?1")?;
            let mut nodes = HashSet::new();
            for path in paths {
                if let Some(node) = stmt
                    .query_row([path], |row| row.get::<_, String>(0))
                    .optional()?
                {
                    nodes.insert(node);
                }
            }
            nodes
        }
        None => HashSet::new(),
    };
    let old_affected = if full_rebuild {
        HashSet::new()
    } else if all_notes_dirty {
        dirty_nodes.clone()
    } else {
        relation_affected_nodes(tx, EdgeTable::Cached, &dirty_nodes)?
    };
    if full_rebuild {
        tx.execute_batch(
            "DELETE FROM cache_relation_edges;
             DELETE FROM cache_relation_closure;
             DELETE FROM cache_promoted_edges;
             DELETE FROM relation_edges;
             DELETE FROM predicate_rules;",
        )?;
    } else {
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS relation_dirty_paths(
               path TEXT PRIMARY KEY
             ) WITHOUT ROWID;
             DELETE FROM relation_dirty_paths;",
        )?;
        let mut insert =
            tx.prepare_cached("INSERT OR IGNORE INTO relation_dirty_paths(path) VALUES(?1)")?;
        for path in dirty_paths.expect("incremental refresh has dirty paths") {
            insert.execute([path])?;
        }
        tx.execute(
            "DELETE FROM relation_edges
              WHERE source_file_id IN (SELECT file_id FROM files
                                        WHERE path IN (SELECT path FROM relation_dirty_paths))",
            [],
        )?;
    }
    let mut predicates = declared.clone();
    let mirrors = {
        let mut stmt = tx.prepare_cached(
            "SELECT key,mirror FROM field_rules WHERE mirror IS NOT NULL ORDER BY key",
        )?;
        stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (field, inverse) in mirrors {
        predicates.add_schema_mirror(&field, &inverse);
    }
    if full_rebuild {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO predicate_rules(name,inverse,symmetric,transitive,max_depth)
             VALUES(?1,?2,?3,?4,?5)",
        )?;
        for (name, definition) in &predicates.definitions {
            stmt.execute(params![
                name,
                definition.inverse,
                definition.symmetric,
                definition.transitive,
                definition.max_depth.unwrap_or(1),
            ])?;
        }
    }

    let authored_edges;
    {
        let source_filter = if full_rebuild {
            String::new()
        } else {
            "AND f.path IN (SELECT path FROM relation_dirty_paths)".to_string()
        };
        let query = format!(
            "SELECT f.path,p.key,NULLIF(p.scope_id,p.file_id),p.value_type,p.value_text,p.value_json,
                    p.byte_start,p.byte_end,f.file_id,p.origin
             FROM properties p JOIN files f ON f.file_id=p.file_id
             WHERE p.conflict=0 AND p.value_type IN ('link','list') {source_filter}
             ORDER BY f.path,p.key,NULLIF(p.scope_id,p.file_id),p.prop_id"
        );
        let mut stmt = tx.prepare_cached(&query)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<u32>>(6)?,
                    row.get::<_, Option<u32>>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, String>(9)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let relation_fields = {
            let mut stmt =
                tx.prepare_cached("SELECT file_id,key FROM field_rules WHERE relation=1")?;
            stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<HashSet<_>>>()?
        };
        let mut pending = Vec::new();
        for (_, key, block_id, value_type, text, json, byte_start, byte_end, file_id, origin) in
            rows
        {
            let Some(value) = relation_property_value(&value_type, text, json) else {
                continue;
            };
            // A declared relation may name its targets without brackets. An undeclared list
            // counts only its `[[...]]` items.
            let targets = if value_type != "list"
                || predicates.definitions.contains_key(&key)
                || relation_fields.contains(&(file_id.clone(), key.clone()))
            {
                typed_link_targets(&value)
            } else {
                bracketed_link_targets(&value)
            };
            for (relation, target_text) in targets {
                // A typed link states its own relation, not the property's. One in the body
                // is read from the link itself below, so only front matter adds it here.
                if relation.is_some() && origin != "frontmatter" {
                    continue;
                }
                let predicate = relation.unwrap_or_else(|| key.clone());
                let target_path = vault
                    .resolve_link(&link_name(&target_text, LinkKind::Wikilink))
                    .filter(|entry| entry.kind == EntryKind::Note)
                    .map(|entry| entry.path.clone());
                pending.push(PendingEdge {
                    predicate,
                    source_file_id: file_id.clone(),
                    target_path,
                    target_text,
                    origin: "authored",
                    block_id: block_id.clone(),
                    byte_start,
                    byte_end,
                    promoted_span: None,
                });
            }
        }
        // `[[name:: target]]` links in the body (REQ-ONT-35).
        let link_filter = if full_rebuild {
            ""
        } else {
            "AND f.path IN (SELECT path FROM relation_dirty_paths)"
        };
        let links = {
            let mut stmt = tx.prepare_cached(&format!(
                "SELECT l.relation,f.file_id,l.target_raw,l.source_block_id,l.byte_start,l.byte_end
                   FROM links l JOIN files f ON f.file_id=l.source_file_id
                  WHERE l.relation IS NOT NULL {link_filter}
                  ORDER BY f.path,l.link_id"
            ))?;
            stmt.query_map([], |row| {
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
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for mut edge in links {
            edge.target_path = vault
                .resolve_link(&link_name(&edge.target_text, LinkKind::Wikilink))
                .filter(|entry| entry.kind == EntryKind::Note)
                .map(|entry| entry.path.clone());
            pending.push(edge);
        }
        authored_edges = pending;
    }
    let mut promoted_edges = Vec::new();

    if predicates
        .definitions
        .values()
        .any(|definition| !definition.promote.is_empty())
    {
        let declarations = predicates
            .definitions
            .iter()
            .filter(|(_, definition)| !definition.promote.is_empty())
            .collect::<Vec<_>>();
        let today = local_today();
        let mut pending = Vec::new();
        let source_filter = if full_rebuild {
            String::new()
        } else {
            "AND f.path IN (SELECT path FROM relation_dirty_paths)".to_string()
        };
        let query = format!(
            "SELECT f.path,f.file_id,l.target_raw,l.source_block_id,l.byte_start,l.byte_end,
                        (SELECT h.heading_path FROM block_ancestry a
                           JOIN blocks h ON h.block_id=a.ancestor_id
                          WHERE a.block_id=l.source_block_id AND h.kind='heading'
                            AND h.heading_path IS NOT NULL
                          ORDER BY a.depth LIMIT 1)
                   FROM links l JOIN files f ON f.file_id=l.source_file_id
                  WHERE l.wiki=1 AND l.kind='wikilink' AND l.relation IS NULL
                    AND l.source_block_id IS NOT NULL
                    AND l.byte_start IS NOT NULL AND l.byte_end IS NOT NULL {source_filter}
                  ORDER BY f.path,l.link_id"
        );
        let link_rows = {
            let mut stmt = tx.prepare_cached(&query)?;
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
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (_, file_id, target_text, block_id, start, end, heading_path) in link_rows {
            let mut properties = effective_property_values_for_block(tx, &block_id)?;
            {
                let mut stmt = tx.prepare_cached(
                    "SELECT key,default_json FROM field_rules
                     WHERE file_id=?1 AND default_json IS NOT NULL",
                )?;
                let defaults = stmt
                    .query_map([&file_id], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for (key, value) in defaults {
                    if !properties.contains_key(&key)
                        && let Ok(value) = serde_json::from_str::<Value>(&value)
                    {
                        properties.insert(key, FormulaValue::from_json(&value));
                    }
                }
            }
            let enclosing_headings = heading_path
                .as_deref()
                .into_iter()
                .flat_map(|path| path.split('#'))
                .collect::<Vec<_>>();
            for (predicate, definition) in &declarations {
                let matches_scope = definition.promote.iter().any(|selector| match selector {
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
                    crate::predicates::PromotionSelector::Heading { heading } => enclosing_headings
                        .iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(heading.as_str())),
                });
                if !matches_scope {
                    continue;
                }
                let target_path = vault
                    .resolve_link(&link_name(&target_text, LinkKind::Wikilink))
                    .filter(|target| target.kind == EntryKind::Note)
                    .map(|target| target.path.clone());
                pending.push(PendingEdge {
                    predicate: (*predicate).clone(),
                    source_file_id: file_id.clone(),
                    target_path,
                    target_text: target_text.clone(),
                    origin: "promoted",
                    block_id: Some(block_id.clone()),
                    byte_start: Some(start),
                    byte_end: Some(end),
                    promoted_span: None,
                });
            }
        }
        promoted_edges = pending;
    }
    insert_edges(tx, merge_origins(authored_edges, promoted_edges))?;

    if full_rebuild {
        tx.execute_batch(
        "INSERT INTO cache_relation_edges(
           predicate,origin_key,source_node,target_node,target_text,origin,block_id,byte_start,byte_end)
           SELECT predicate,origin_key,source_node,target_node,target_text,origin,block_id,byte_start,byte_end
             FROM relation_edges_expanded;
         INSERT INTO cache_promoted_edges(
           predicate,origin_key,source_node,target_node,target_text,origin,block_id,byte_start,byte_end)
           SELECT predicate,origin_key,source_node,target_node,target_text,origin,block_id,byte_start,byte_end
             FROM promoted_edges;
         INSERT INTO cache_relation_closure(predicate,source_node,target_node,depth)
           SELECT predicate,source_node,target_node,depth FROM relation_closure;",
        )?;
    } else {
        let mut affected = old_affected;
        if !all_notes_dirty {
            affected.extend(relation_affected_nodes(tx, EdgeTable::Live, &dirty_nodes)?);
        }
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS relation_affected_temp(
               node TEXT PRIMARY KEY
             ) WITHOUT ROWID;
             DELETE FROM relation_affected_temp;",
        )?;
        let mut insert =
            tx.prepare_cached("INSERT OR IGNORE INTO relation_affected_temp(node) VALUES(?1)")?;
        for node in &affected {
            insert.execute([node])?;
        }
        tx.execute(
            "DELETE FROM cache_relation_edges
              WHERE source_node IN (SELECT node FROM relation_affected_temp)",
            [],
        )?;
        tx.execute(
            "INSERT INTO cache_relation_edges(
               predicate,origin_key,source_node,target_node,target_text,origin,block_id,byte_start,byte_end)
             SELECT predicate,origin_key,source_node,target_node,target_text,origin,block_id,byte_start,byte_end
               FROM relation_edges_expanded
              WHERE source_node IN (SELECT node FROM relation_affected_temp)",
            [],
        )?;
        tx.execute(
            "DELETE FROM cache_promoted_edges
              WHERE source_node IN (SELECT file_id FROM files
                                     WHERE path IN (SELECT path FROM relation_dirty_paths))",
            [],
        )?;
        tx.execute(
            "INSERT INTO cache_promoted_edges(
               predicate,origin_key,source_node,target_node,target_text,origin,block_id,byte_start,byte_end)
             SELECT predicate,origin_key,source_node,target_node,target_text,origin,block_id,byte_start,byte_end
               FROM promoted_edges
              WHERE source_path IN (SELECT path FROM relation_dirty_paths)",
            [],
        )?;
        tx.execute(
            "DELETE FROM cache_relation_closure
              WHERE source_node IN (SELECT node FROM relation_affected_temp)",
            [],
        )?;
        let predicates = {
            let mut stmt = tx.prepare_cached(
                "SELECT edges.predicate,COALESCE(r.max_depth,1)
                   FROM (SELECT DISTINCT predicate FROM relation_edges_expanded) edges
                   LEFT JOIN predicate_rules r ON r.name=edges.predicate
                  ORDER BY edges.predicate",
            )?;
            stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let affected_note_count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM files f
              WHERE f.file_id IN (SELECT node FROM relation_affected_temp)",
            [],
            |row| row.get(0),
        )?;
        if affected_note_count == note_count {
            // A bulk change can make every source eligible for refresh. The Appendix A
            // closure view evaluates that case set-wise and avoids one recursive query
            // per source while preserving the same transaction and oracle definition.
            tx.execute("DELETE FROM cache_relation_closure", [])?;
            tx.execute(
                "INSERT INTO cache_relation_closure(predicate,source_node,target_node,depth)
                 SELECT predicate,source_node,target_node,depth FROM relation_closure",
                [],
            )?;
        } else {
            let mut insert = tx.prepare_cached(
                "INSERT INTO cache_relation_closure(predicate,source_node,target_node,depth)
                 VALUES(?1,?2,?3,?4)",
            )?;
            for (predicate, max_depth) in predicates {
                for source in &affected {
                    for (target, depth) in
                        relation_closure_from_source(tx, &predicate, source, max_depth)?
                    {
                        insert.execute(params![predicate, source, target, depth as i64])?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Stores the note each link names now. A link's text does not change when a note is added,
/// removed or renamed, but what it names can, so those resolve every link again (`None`).
/// Otherwise only the links of the rewritten notes are new.
pub(super) fn refresh_link_targets(
    tx: &Transaction<'_>,
    vault: &Vault,
    dirty_paths: Option<&HashSet<String>>,
) -> Result<()> {
    if dirty_paths.is_some_and(HashSet::is_empty) {
        return Ok(());
    }
    let file_ids = {
        let mut stmt = tx.prepare_cached("SELECT path,file_id FROM files")?;
        stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?
    };
    let sources = dirty_paths.map(|paths| {
        paths
            .iter()
            .filter_map(|path| file_ids.get(path))
            .collect::<Vec<_>>()
    });
    let links = {
        const COLUMNS: &str = "SELECT link_id,target_raw,kind FROM links";
        let row = |row: &rusqlite::Row<'_>| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        };
        match sources {
            None => tx
                .prepare_cached(COLUMNS)?
                .query_map([], row)?
                .collect::<rusqlite::Result<Vec<_>>>()?,
            Some(sources) => {
                let mut stmt = tx.prepare_cached(&format!("{COLUMNS} WHERE source_file_id=?1"))?;
                let mut links = Vec::new();
                for source in sources {
                    for link in stmt.query_map([source], row)? {
                        links.push(link?);
                    }
                }
                links
            }
        }
    };
    let mut update = tx.prepare_cached(
        "UPDATE links SET target_file_id=?2 WHERE link_id=?1 AND target_file_id IS NOT ?2",
    )?;
    for (link_id, target, kind) in links {
        let kind = match kind.as_str() {
            "embed" => LinkKind::Embed,
            "markdown" => LinkKind::Markdown,
            _ => LinkKind::Wikilink,
        };
        let target = vault
            .resolve_link(&link_name(&target, kind))
            .filter(|entry| entry.kind == EntryKind::Note)
            .and_then(|entry| file_ids.get(&entry.path));
        update.execute(params![link_id, target])?;
    }
    Ok(())
}

pub(super) fn refresh_link_diagnostics(tx: &Transaction<'_>, vault: &Vault) -> Result<()> {
    tx.execute(
        "DELETE FROM diagnostics WHERE source_tag='metadata' AND code IN ('ambiguous_link','alias_collision','unresolved_alias')",
        [],
    )?;

    let mut file_values = HashMap::<(String, String), Value>::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT file_id,key,value_type,value_text,COALESCE(value_num,value_int),value_json
               FROM properties WHERE scope_id=file_id AND conflict=0",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                get_number(row, 4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?;
        for row in rows {
            let (file_id, key, value_type, text, number, json) = row?;
            let value = if value_type == "number" {
                number.map(Value::Number)
            } else {
                relation_property_value(&value_type, text, json)
            };
            if let Some(value) = value {
                file_values.insert((file_id, key.to_lowercase()), value);
            }
        }
    }
    {
        let mut stmt = tx.prepare_cached(
            "SELECT file_id,key,default_json FROM field_rules WHERE default_json IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (file_id, key, json) = row?;
            if let Ok(value) = serde_json::from_str(&json) {
                file_values
                    .entry((file_id, key.to_lowercase()))
                    .or_insert(value);
            }
        }
    }

    let mut policies = HashMap::<String, Vec<String>>::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT file_id,disambiguate_json FROM field_rules
             WHERE value_type='link' AND disambiguate_json!='[]'
             ORDER BY file_id,display_order",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (file_id, json) = row?;
            if let Ok(keys) = serde_json::from_str::<Vec<String>>(&json) {
                let entry = policies.entry(file_id).or_default();
                for key in keys {
                    if !entry
                        .iter()
                        .any(|seen| seen.to_lowercase() == key.to_lowercase())
                    {
                        entry.push(key);
                    }
                }
            }
        }
    }

    let mut aliases = BTreeMap::<String, Vec<(String, String)>>::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT a.key,f.file_id,f.path FROM aliases a JOIN files f ON f.file_id=a.file_id
             ORDER BY a.key,f.path",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (key, file_id, path) = row?;
            let group = aliases.entry(key).or_default();
            if !group.iter().any(|(seen_id, _)| *seen_id == file_id) {
                group.push((file_id, path));
            }
        }
    }

    let mut insert = tx.prepare_cached(
        "INSERT INTO diagnostics(file_id,code,severity,message,source_tag,key,byte_start,byte_end)
         VALUES(?1,?2,'warning',?3,'metadata',?4,?5,?6)",
    )?;
    for (alias, group) in aliases.iter().filter(|(_, group)| group.len() > 1) {
        for left in 0..group.len() {
            for right in left + 1..group.len() {
                let (left_id, left_path) = &group[left];
                let (right_id, right_path) = &group[right];
                let mut keys = policies.get(left_id).cloned().unwrap_or_default();
                for key in policies.get(right_id).into_iter().flatten() {
                    if !keys
                        .iter()
                        .any(|seen| seen.to_lowercase() == key.to_lowercase())
                    {
                        keys.push(key.clone());
                    }
                }
                let distinguishable = keys.iter().any(|key| {
                    match (
                        file_values.get(&(left_id.clone(), key.to_lowercase())),
                        file_values.get(&(right_id.clone(), key.to_lowercase())),
                    ) {
                        (Some(left), Some(right)) => left != right,
                        _ => false,
                    }
                });
                let collides = !distinguishable;
                if collides {
                    for (file_id, other_path) in
                        [(left_id.clone(), right_path), (right_id.clone(), left_path)]
                    {
                        insert.execute(params![
                            file_id,
                            "alias_collision",
                            format!(
                                "Alias '{alias}' is also declared by {other_path}; compared keys: {}.",
                                if keys.is_empty() { "(none)".into() } else { keys.join(", ") }
                            ),
                            None::<String>,
                            None::<u32>,
                            None::<u32>,
                        ])?;
                    }
                }
            }
        }
    }

    let mut stems = HashMap::<String, Vec<String>>::new();
    for entry in vault.notes() {
        if let Some(stem) = Path::new(&entry.path)
            .file_stem()
            .and_then(|stem| stem.to_str())
        {
            stems
                .entry(stem.to_lowercase())
                .or_default()
                .push(entry.path.clone());
        }
    }
    let mut aliases_by_key = HashMap::<String, Vec<(String, String)>>::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT a.key,a.alias,f.path FROM aliases a JOIN files f ON f.file_id=a.file_id
             ORDER BY a.key,f.path",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (key, alias, path) = row?;
            let matches = aliases_by_key.entry(key).or_default();
            // One note listing the alias twice (in another case) is still one match.
            if !matches.iter().any(|(seen, _)| *seen == path) {
                matches.push((path, alias));
            }
        }
    }
    let link_rows = {
        let mut stmt = tx.prepare_cached(
            "SELECT f.file_id,f.path,l.target_raw,l.byte_start,l.byte_end
               FROM links l JOIN files f ON f.file_id=l.source_file_id
              WHERE l.wiki=1 AND l.byte_start IS NOT NULL AND l.byte_end IS NOT NULL
              ORDER BY f.path,l.link_id",
        )?;
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, u32>(3)?,
                row.get::<_, u32>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (file_id, _source_path, target, byte_start, byte_end) in link_rows {
        if target.contains('/') {
            continue;
        }
        let name = target.split(['#', '|']).next().unwrap_or("").trim();
        if name.is_empty() {
            continue;
        }
        let exact_path = if Path::new(name).extension().is_some() {
            name.to_string()
        } else {
            format!("{name}.md")
        };
        if vault.lookup(&exact_path).is_ok() {
            continue;
        }
        let stem = Path::new(name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(name)
            .to_lowercase();
        let candidates = stems.get(&stem).cloned().unwrap_or_default();
        if candidates.len() > 1 {
            insert.execute(params![
                file_id,
                "ambiguous_link",
                format!(
                    "Bare link '{name}' matches multiple notes: {}.",
                    candidates.join(", ")
                ),
                None::<String>,
                byte_start,
                byte_end,
            ])?;
        } else if candidates.is_empty()
            && let Some(matches) = aliases_by_key.get(&name.to_lowercase())
            && matches.len() == 1
        {
            let (path, alias) = &matches[0];
            let target = path.strip_suffix(".md").unwrap_or(path);
            insert.execute(params![
                file_id,
                "unresolved_alias",
                format!(
                    "Bare link '{name}' matches an alias, but aliases are not link targets. Use [[{target}|{alias}]]."
                ),
                None::<String>,
                byte_start,
                byte_end,
            ])?;
        }
    }
    Ok(())
}

pub(super) fn refresh_shape_condition_diagnostics(
    tx: &Transaction<'_>,
    vault: &Vault,
    schemas: &SchemaRegistry,
) -> Result<()> {
    let shape_schema_ids = schemas
        .requires_if_schema_ids()
        .into_iter()
        .collect::<HashSet<_>>();
    if shape_schema_ids.is_empty() {
        tx.execute(
            "DELETE FROM diagnostics WHERE source_tag='metadata' AND code='shape_requires_if'",
            [],
        )?;
        return Ok(());
    }
    let reader = IndexReader::borrowed(tx);
    let notes = {
        let mut stmt = tx.prepare_cached(
            "SELECT DISTINCT f.file_id,f.path,m.schema_id FROM schema_matches m
             JOIN files f ON f.file_id=m.file_id ORDER BY f.path,m.schema_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let mut matched = BTreeMap::<String, String>::new();
        for row in rows {
            let (file_id, path, schema_id) = row?;
            if shape_schema_ids.contains(&schema_id) {
                matched.entry(file_id).or_insert(path);
            }
        }
        matched.into_iter().collect::<Vec<_>>()
    };
    if notes.is_empty() {
        return Ok(());
    }
    let metrics = QueryMetrics {
        backlinks: reader.backlink_metrics(vault)?,
        relations: reader.relation_metrics(vault)?,
    };
    let derivations = crate::derivations::DerivationRegistry::load(vault.root());
    let request = QueryRequest {
        scope: QueryScope::Notes,
        filters: Vec::new(),
        formula_ids: Vec::new(),
        cursor: None,
        page_size: 1,
        today: local_today(),
        note: None,
    };
    let mut insert = tx.prepare_cached(
        "INSERT INTO diagnostics(file_id,code,severity,message,source_tag,schema_id,key,byte_start,byte_end)
         VALUES(?1,'shape_requires_if','warning',?2,'metadata',?3,?4,?5,?6)",
    )?;
    for (file_id, path) in notes {
        tx.execute(
            "DELETE FROM diagnostics WHERE file_id=?1 AND source_tag='metadata' AND code='shape_requires_if'",
            [&file_id],
        )?;
        let metadata = reader.note_metadata(&file_id)?;
        let resolved = schemas.resolve_with_tags(
            &path,
            &metadata.properties,
            &reader.note_body_tags(&file_id)?,
        );
        let mut properties = reader.note_properties(&file_id)?;
        reader.add_virtual_relation_properties(&path, &metrics.relations, &mut properties);
        reader.add_relation_diagnostics(&path, &metrics.relations, &mut properties);
        let mut guard = EvalGuard::default();
        reader.add_derived_properties(
            vault,
            &file_id,
            &path,
            None,
            &mut properties,
            DerivationContext {
                registry: &derivations,
                request: &request,
                metrics: &metrics,
                guard: &mut guard,
                exclude_shape_diagnostics: true,
                known_properties: None,
            },
        )?;
        let mut context = DerivationContext {
            registry: &derivations,
            request: &request,
            metrics: &metrics,
            guard: &mut guard,
            exclude_shape_diagnostics: true,
            known_properties: None,
        };
        let roots = resolved
            .shapes
            .iter()
            .filter_map(|(_, shape)| {
                let (kind, body) = crate::metadata::shape_constraint(shape)?;
                (kind == "requires_if")
                    .then(|| body.get("when").and_then(Value::as_str))
                    .flatten()
            })
            .filter_map(|source| FormulaProgram::compile(source).ok())
            .collect::<Vec<_>>();
        let data = reader.formula_data(
            vault,
            &file_id,
            &path,
            None,
            &properties,
            &roots,
            &mut context,
        )?;

        for diagnostic in schemas.validate_requires_if_with_data(&resolved, &metadata, &data) {
            insert.execute(params![
                file_id,
                diagnostic.message,
                diagnostic.schema_id,
                diagnostic.key,
                diagnostic.span.as_ref().map(|span| span.start),
                diagnostic.span.as_ref().map(|span| span.end),
            ])?;
        }
    }
    Ok(())
}

/// One stored relation edge waiting for its assertion key.
struct PendingEdge {
    predicate: String,
    source_file_id: String,
    target_path: Option<String>,
    target_text: String,
    origin: &'static str,
    block_id: Option<String>,
    byte_start: Option<u32>,
    byte_end: Option<u32>,
    /// The promoted link's span, set only on an authored edge that is also promoted.
    promoted_span: Option<(u32, u32)>,
}

/// Folds each promoted edge into the authored edge it duplicates, so an assertion present in
/// both forms is one row with origin `both`. Two edges are the same assertion when they share
/// source note, predicate and target, and the promoted link sits in the authored edge's block or
/// inside its span. A promoted edge pairs with at most one authored edge and the other way round,
/// so repeated links stay repeated rows.
fn merge_origins(authored: Vec<PendingEdge>, promoted: Vec<PendingEdge>) -> Vec<PendingEdge> {
    type Group = (String, String, Option<String>, String);
    fn group(edge: &PendingEdge) -> Group {
        let (path, text) = match &edge.target_path {
            Some(path) => (Some(path.clone()), String::new()),
            None => (None, edge.target_text.clone()),
        };
        (
            edge.source_file_id.clone(),
            edge.predicate.clone(),
            path,
            text,
        )
    }
    let mut edges = authored;
    let mut open = HashMap::<Group, Vec<usize>>::new();
    for (index, edge) in edges.iter().enumerate() {
        if edge.block_id.is_some() {
            open.entry(group(edge)).or_default().push(index);
        }
    }
    let mut rest = Vec::new();
    for edge in promoted {
        let Some((start, end)) = edge.byte_start.zip(edge.byte_end) else {
            rest.push(edge);
            continue;
        };
        let twin = open.get_mut(&group(&edge)).and_then(|candidates| {
            let position = candidates.iter().position(|&index| {
                let authored = &edges[index];
                authored.block_id == edge.block_id
                    || authored
                        .byte_start
                        .zip(authored.byte_end)
                        .is_some_and(|(a, b)| a <= start && end <= b)
            })?;
            Some(candidates.remove(position))
        });
        match twin {
            Some(index) => {
                edges[index].origin = "both";
                edges[index].promoted_span = Some((start, end));
            }
            None => rest.push(edge),
        }
    }
    edges.extend(rest);
    edges
}

/// Inserts edges. Their `assertion_key` is filled in by `qualifiers::refresh_qualifiers`, which
/// owns the key conventions so edges and qualifiers always agree.
fn insert_edges(tx: &Transaction<'_>, pending: Vec<PendingEdge>) -> Result<()> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO relation_edges(
           predicate,target_raw,origin,source_file_id,source_scope_id,target_file_id,
           assertion_key,byte_start,byte_end)
         VALUES(?1,?2,?3,?4,?5,(SELECT file_id FROM files WHERE path=?6),'',?7,?8)",
    )?;
    let mut unavailable = tx.prepare_cached(
        "INSERT INTO relation_edge_unavailable_targets(edge_id,target_path)
         SELECT edge_id,?2 FROM relation_edges WHERE edge_id=?1 AND target_file_id IS NULL",
    )?;
    let mut promotion = tx.prepare_cached(
        "INSERT INTO relation_edge_promotions(edge_id,byte_start,byte_end) VALUES(?1,?2,?3)",
    )?;
    for edge in pending {
        insert.execute(params![
            edge.predicate,
            edge.target_text,
            edge.origin,
            edge.source_file_id,
            edge.block_id.as_deref().unwrap_or(&edge.source_file_id),
            edge.target_path,
            edge.byte_start,
            edge.byte_end,
        ])?;
        let edge_id = tx.last_insert_rowid();
        if let Some(path) = &edge.target_path {
            unavailable.execute(params![edge_id, path])?;
        }
        if let Some((start, end)) = edge.promoted_span {
            promotion.execute(params![edge_id, start, end])?;
        }
    }
    Ok(())
}
