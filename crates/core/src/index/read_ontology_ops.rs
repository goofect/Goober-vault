//! Read-only ontology queries for extensions (roadmap section 8, W4): the declared concept
//! schemes, and a bounded walk along one predicate. Nothing here names a predicate or a
//! scheme; callers pass them. Every answer is capped and says when it was cut.

use super::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The most notes one traversal returns.
pub const MAX_TRAVERSE_NODES: usize = 1000;
/// The deepest walk one traversal makes, whatever the predicate allows (the hard cap on
/// `max_depth` in `predicates.json`).
pub const MAX_TRAVERSE_DEPTH: u8 = 32;
/// Used when the predicate declares no `max_depth` (roadmap section 11).
pub const DEFAULT_TRAVERSE_DEPTH: u8 = 12;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OntologyScheme {
    pub scheme_id: String,
    pub title: String,
    pub base_uri: Option<String>,
    pub pack_id: Option<String>,
    /// `vault` or `pack`.
    pub origin: String,
    pub concepts: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraverseDirection {
    Outgoing,
    Incoming,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TraverseNode {
    pub path: String,
    /// Hops from the start note; the start note is 0.
    pub depth: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TraverseEdge {
    pub source: String,
    pub target: String,
    /// `stored` (written in a note, or its declared inverse or symmetric mirror) and/or
    /// `inferred` (from `cache_inferred_edges`).
    pub origins: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Traversal {
    pub predicate: String,
    pub nodes: Vec<TraverseNode>,
    pub edges: Vec<TraverseEdge>,
    /// True when `limit` stopped the walk before it ran out of edges within `max_depth`.
    pub truncated: bool,
}

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    /// Every declared scheme with the number of concepts it holds, in id order.
    pub fn ontology_schemes(&self) -> Result<Vec<OntologyScheme>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.scheme_id, s.title, s.base_uri, s.pack_id, s.origin,
                    (SELECT COUNT(*) FROM entities e
                      WHERE e.scheme_id = s.scheme_id AND e.entity_kind = 'concept')
               FROM schemes s ORDER BY s.scheme_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(OntologyScheme {
                scheme_id: r.get(0)?,
                title: r.get(1)?,
                base_uri: r.get(2)?,
                pack_id: r.get(3)?,
                origin: r.get(4)?,
                concepts: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Walks `predicate` from the note at `start`, breadth first, up to `max_depth` hops
    /// and `limit` notes. Stored edges include the virtual rows a declared `inverse` or
    /// `symmetric` adds; with `include_inferred`, the derived edges in
    /// `cache_inferred_edges` are walked too. Both ends of an edge are notes.
    pub fn traverse(
        &self,
        start: &str,
        predicate: &str,
        direction: TraverseDirection,
        max_depth: u8,
        limit: usize,
        include_inferred: bool,
    ) -> Result<Traversal> {
        let limit = limit.clamp(1, MAX_TRAVERSE_NODES);
        let (stored_sql, inferred_sql) = match direction {
            TraverseDirection::Outgoing => (
                "SELECT target_path FROM relation_edges_expanded
                  WHERE predicate = ?1 AND source_path = ?2 AND target_path IS NOT NULL",
                "SELECT t.path FROM cache_inferred_edges i
                   JOIN files s ON s.file_id = i.source_entity_id
                   JOIN files t ON t.file_id = i.target_entity_id
                  WHERE i.predicate = ?1 AND s.path = ?2",
            ),
            TraverseDirection::Incoming => (
                "SELECT source_path FROM relation_edges_expanded
                  WHERE predicate = ?1 AND target_path = ?2 AND target_path IS NOT NULL",
                "SELECT s.path FROM cache_inferred_edges i
                   JOIN files s ON s.file_id = i.source_entity_id
                   JOIN files t ON t.file_id = i.target_entity_id
                  WHERE i.predicate = ?1 AND t.path = ?2",
            ),
        };
        let mut stored = self.conn.prepare_cached(stored_sql)?;
        let mut inferred = self.conn.prepare_cached(inferred_sql)?;

        let mut depth_of: BTreeMap<String, u8> = BTreeMap::new();
        let mut edges: BTreeMap<(String, String), BTreeSet<&'static str>> = BTreeMap::new();
        let mut queue = VecDeque::new();
        let mut truncated = false;
        depth_of.insert(start.to_string(), 0);
        queue.push_back(start.to_string());
        while let Some(current) = queue.pop_front() {
            let depth = depth_of[&current];
            if depth >= max_depth {
                continue;
            }
            let mut neighbours: Vec<(String, &'static str)> = Vec::new();
            for (statement, origin) in [(&mut stored, "stored"), (&mut inferred, "inferred")] {
                if origin == "inferred" && !include_inferred {
                    continue;
                }
                let rows =
                    statement.query_map(params![predicate, current], |r| r.get::<_, String>(0))?;
                for row in rows {
                    neighbours.push((row?, origin));
                }
            }
            neighbours.sort();
            for (other, origin) in neighbours {
                if !depth_of.contains_key(&other) {
                    if depth_of.len() >= limit {
                        truncated = true;
                        continue;
                    }
                    depth_of.insert(other.clone(), depth + 1);
                    queue.push_back(other.clone());
                }
                let key = match direction {
                    TraverseDirection::Outgoing => (current.clone(), other),
                    TraverseDirection::Incoming => (other, current.clone()),
                };
                edges.entry(key).or_default().insert(origin);
            }
        }
        let mut nodes: Vec<TraverseNode> = depth_of
            .into_iter()
            .map(|(path, depth)| TraverseNode { path, depth })
            .collect();
        nodes.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.path.cmp(&b.path)));
        Ok(Traversal {
            predicate: predicate.to_string(),
            nodes,
            edges: edges
                .into_iter()
                .map(|((source, target), origins)| TraverseEdge {
                    source,
                    target,
                    origins: origins.into_iter().map(str::to_string).collect(),
                })
                .collect(),
            truncated,
        })
    }
}

/// One note-to-note edge for export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExportEdge {
    pub predicate: String,
    pub source: String,
    pub target: String,
    /// `stored` and/or `inferred`.
    pub origins: Vec<String>,
}

/// A finding of the opt-in SKOS label lint (roadmap section 6, interop boundary).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkosFinding {
    /// SKOS integrity condition: `S13` or `S14`.
    pub code: &'static str,
    pub severity: &'static str,
    pub entity_id: String,
    pub message: String,
}

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    /// Every stored note-to-note edge, and with `include_inferred` the inferred ones too,
    /// sorted by predicate, source and target. Virtual `inverse` and `symmetric` mirrors are
    /// not exported: they follow from the declarations, which the export does not carry.
    pub fn export_edges(&self, include_inferred: bool) -> Result<Vec<ExportEdge>> {
        let mut edges: BTreeMap<(String, String, String), BTreeSet<&'static str>> = BTreeMap::new();
        let mut stored = self.conn.prepare_cached(
            "SELECT DISTINCT predicate, source_path, target_path FROM relation_edge_facets
              WHERE target_path IS NOT NULL",
        )?;
        for row in stored.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            edges.entry(row?).or_default().insert("stored");
        }
        if include_inferred {
            let mut inferred = self.conn.prepare_cached(
                "SELECT DISTINCT i.predicate, s.path, t.path FROM cache_inferred_edges i
                   JOIN files s ON s.file_id = i.source_entity_id
                   JOIN files t ON t.file_id = i.target_entity_id",
            )?;
            for row in inferred.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })? {
                edges.entry(row?).or_default().insert("inferred");
            }
        }
        Ok(edges
            .into_iter()
            .map(|((predicate, source, target), origins)| ExportEdge {
                predicate,
                source,
                target,
                origins: origins.into_iter().map(str::to_string).collect(),
            })
            .collect())
    }

    /// SKOS S13 (preferred, alternative and hidden labels are pairwise disjoint) and S14 (at
    /// most one preferred label per language) over the declared concepts. Optional export
    /// diagnostics only: nothing here constrains the vault.
    pub fn skos_label_findings(&self) -> Result<Vec<SkosFinding>> {
        let mut findings = Vec::new();
        let mut shared = self.conn.prepare_cached(
            "SELECT a.entity_id, a.label, a.lang, a.kind, b.kind
               FROM concept_labels a JOIN concept_labels b
                 ON a.entity_id = b.entity_id AND a.label = b.label AND a.lang = b.lang
                AND a.label_id < b.label_id AND a.kind <> b.kind
              WHERE a.kind IN ('pref','alt','hidden') AND b.kind IN ('pref','alt','hidden')
              ORDER BY a.entity_id, a.label, a.lang, a.kind, b.kind",
        )?;
        for row in shared.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })? {
            let (entity_id, label, lang, first, second) = row?;
            let lang = if lang.is_empty() {
                "no language".to_string()
            } else {
                lang
            };
            findings.push(SkosFinding {
                code: "S13",
                severity: "warning",
                message: format!(
                    "'{label}' ({lang}) is both a {first} and a {second} label of {entity_id}."
                ),
                entity_id,
            });
        }
        let mut many = self.conn.prepare_cached(
            "SELECT entity_id, lang, COUNT(*) FROM concept_labels WHERE kind = 'pref'
              GROUP BY entity_id, lang HAVING COUNT(*) > 1 ORDER BY entity_id, lang",
        )?;
        for row in many.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })? {
            let (entity_id, lang, count) = row?;
            let lang = if lang.is_empty() {
                "no language".to_string()
            } else {
                lang
            };
            findings.push(SkosFinding {
                code: "S14",
                severity: "warning",
                message: format!("{entity_id} has {count} preferred labels in {lang}."),
                entity_id,
            });
        }
        Ok(findings)
    }
}
