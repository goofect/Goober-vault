//! IndexReader: the ontology overlay of one note, and concept lookup (Rekey PR 4 read side).
//!
//! Everything here reads rows the indexer derived from files: entity labels, redirects,
//! inferred edges with their traces, and the qualifiers beside a note's relations. Nothing
//! names a note type, a property or a predicate. A vault with no `.notes-app/` declarations
//! yields only a note's own title and alias labels, no redirects, no inferred edges and no
//! qualifiers, so callers can hide every section that is empty.

use super::*;

/// How many rows one overlay list returns. A breach drops nothing silently: the matching
/// `*_truncated` flag says the list was cut.
const MAX_OVERLAY_ROWS: usize = 200;

/// A note, block or concept an overlay row points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OverlayEntityRef {
    pub entity_id: String,
    /// `note`, `block`, `concept`, `external` or `reference`.
    pub kind: String,
    /// The vault-relative note path, for a note or a block. `None` for a concept.
    pub path: Option<String>,
    /// The note title, or a concept's preferred label.
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OverlayLabel {
    pub label: String,
    pub lang: String,
    /// `pref`, `alt`, `notation`, `symbol` or `hidden`.
    pub kind: String,
    pub scope_note: Option<String>,
    /// `frontmatter`, `scheme`, `pack` or `catalog`.
    pub origin: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OverlayRedirect {
    pub other: OverlayEntityRef,
    /// `merged_into`, `split_into` or `replaced_by`.
    pub kind: String,
    #[ts(type = "number | null")]
    pub effective_year: Option<i64>,
}

/// One edge in an inference trace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OverlayTraceStep {
    pub predicate: String,
    pub source: OverlayEntityRef,
    pub target: OverlayEntityRef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OverlayDirection {
    /// The note is the inferred edge's source.
    Out,
    /// The note is the inferred edge's target.
    In,
}

/// An edge implied by a declared predicate rule. Never a stored edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OverlayInferredEdge {
    pub predicate: String,
    pub direction: OverlayDirection,
    /// The note at the other end.
    pub other: OverlayEntityRef,
    #[ts(type = "number")]
    pub depth: i64,
    /// `inverse`, `symmetric`, `sub_property`, `chain`, `transitive` or `derived_rule`.
    pub rule_kind: String,
    pub rule_id: String,
    /// The stored edges the inference followed. Empty when the trace is not understood.
    pub trace: Vec<OverlayTraceStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OverlayQualifier {
    pub key: String,
    pub value_type: String,
    /// The value as text; `None` for an unset value.
    pub value: Option<String>,
    /// `span`, `child_block`, `catalog` or `pack`.
    pub origin: String,
}

/// A stored relation of the note that has qualifiers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OverlayAssertion {
    pub predicate: String,
    /// The target as the index knows it: a note path, or the text written.
    pub target: String,
    pub qualifiers: Vec<OverlayQualifier>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NoteOverlay {
    pub entity_id: String,
    /// `active`, `deprecated`, `split` or `merged`.
    pub status: String,
    pub labels: Vec<OverlayLabel>,
    /// Entities this note was merged into, split into or replaced by.
    pub redirects_out: Vec<OverlayRedirect>,
    /// Entities that were merged into, split into or replaced by this note.
    pub redirects_in: Vec<OverlayRedirect>,
    pub inferred: Vec<OverlayInferredEdge>,
    pub inferred_truncated: bool,
    pub assertions: Vec<OverlayAssertion>,
}

/// One inferred edge between two notes, for a view that draws relations. Edges whose end
/// is not a note are left out: a view row is a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct InferredEdgeRow {
    pub predicate: String,
    pub source_path: String,
    pub target_path: String,
    #[ts(type = "number")]
    pub depth: i64,
    /// `inverse`, `symmetric`, `sub_property`, `chain`, `transitive` or `derived_rule`.
    pub rule_kind: String,
    /// Note paths along the stored edges the inference followed, in order. Empty when the
    /// trace is not understood.
    pub via: Vec<String>,
}

/// What a link or a preview adds for a note beyond its name: why it was found, or that it
/// has been replaced. Only notes with something to say are returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NoteBadge {
    pub path: String,
    /// `active`, `deprecated`, `split` or `merged`.
    pub status: String,
    /// What the note was merged into, split into or replaced by.
    pub redirect: Option<OverlayEntityRef>,
    pub redirect_kind: Option<String>,
    /// Labels from schemes, packs or the catalog (not the note's own title and aliases).
    pub labels: Vec<String>,
}

/// The inferred edges of one predicate, capped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct InferredEdges {
    pub edges: Vec<InferredEdgeRow>,
    /// True when more rows exist than were asked for.
    pub truncated: bool,
}

/// A declared reference concept, for lookup. Concepts are not files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OverlayConcept {
    pub entity_id: String,
    pub scheme_id: Option<String>,
    pub scheme_title: Option<String>,
    pub uri: Option<String>,
    pub status: String,
    /// The label that matched the query, when it was not the preferred one.
    pub matched_label: Option<String>,
    pub labels: Vec<OverlayLabel>,
    pub redirects_out: Vec<OverlayRedirect>,
}

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    /// The overlay of the note at `path`, or `None` when it is not an indexed note.
    pub fn note_overlay(&self, path: &str) -> Result<Option<NoteOverlay>> {
        let Some(file_id) = self
            .conn
            .query_row("SELECT file_id FROM files WHERE path = ?1", [path], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
        else {
            return Ok(None);
        };
        // The overlay rows are written with the note; a note the indexer has not reached
        // yet simply has none.
        let status: String = self
            .conn
            .query_row(
                "SELECT status FROM entities WHERE entity_id = ?1",
                [&file_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_else(|| "active".to_string());
        let (inferred, inferred_truncated) = self.inferred_for(&file_id)?;
        Ok(Some(NoteOverlay {
            labels: self.labels_of(&file_id)?,
            redirects_out: self.redirects(&file_id, true)?,
            redirects_in: self.redirects(&file_id, false)?,
            inferred,
            inferred_truncated,
            assertions: self.assertions_of(path)?,
            entity_id: file_id,
            status,
        }))
    }

    /// The note-to-note edges the declared rules imply, one per predicate, source and target,
    /// as saved-view edges with the single origin `inferred` (roadmap section 6, tier 5). A
    /// graph view draws them beside the stored edges; a stored edge is never repeated here.
    /// Rows whose ends are blocks or concepts are not note edges and are left out.
    pub(super) fn inferred_view_edges(
        &self,
        lens: Option<&crate::views::ViewLens>,
    ) -> Result<Vec<crate::views::SavedViewEdge>> {
        let max_hops = lens.and_then(|lens| lens.max_inference_hops);
        let filters = lens
            .and_then(|lens| lens.qualifier_filter.as_deref())
            .unwrap_or_default();
        let mut stmt = self.conn.prepare_cached(
            "SELECT i.predicate, s.path, t.path, i.depth, i.propagated_qual_json
               FROM cache_inferred_edges i
               JOIN files s ON s.file_id = i.source_entity_id
               JOIN files t ON t.file_id = i.target_entity_id
              ORDER BY i.predicate, s.path, t.path",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut seen = std::collections::BTreeSet::new();
        let mut edges = Vec::new();
        for row in rows {
            let (predicate, source, target, depth, propagated) = row?;
            if max_hops.is_some_and(|max| depth > i64::from(max)) {
                continue;
            }
            if !filters.is_empty() && !propagated_qualifiers_match(propagated.as_deref(), filters) {
                continue;
            }
            if seen.insert((predicate.clone(), source.clone(), target.clone())) {
                edges.push(crate::views::SavedViewEdge {
                    predicate,
                    source,
                    target,
                    origins: vec!["inferred".to_string()],
                });
            }
        }
        Ok(edges)
    }

    /// The stored note-to-note edges, as (predicate, source path, target path), whose
    /// qualifiers satisfy every filter in `filters`.
    pub(super) fn stored_edges_with_qualifiers(
        &self,
        filters: &[crate::views::ViewQualifierFilter],
    ) -> Result<std::collections::BTreeSet<(String, String, String)>> {
        let mut allowed: Option<std::collections::BTreeSet<(String, String, String)>> = None;
        for filter in filters {
            let mut stmt = self.conn.prepare_cached(
                "SELECT DISTINCT e.predicate, s.path, t.path
                   FROM relation_edges e
                   JOIN files s ON s.file_id = e.source_file_id
                   JOIN files t ON t.file_id = e.target_file_id
                   JOIN assertion_qualifiers q ON q.assertion_key = e.assertion_key
                  WHERE q.key = ?1
                    AND (?2 IS NULL
                         OR COALESCE(q.value_text, CAST(q.value_int AS TEXT), CAST(q.value_num AS TEXT)) = ?2)",
            )?;
            let found = stmt
                .query_map(params![filter.key, filter.equals], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?
                .collect::<rusqlite::Result<std::collections::BTreeSet<_>>>()?;
            allowed = Some(match allowed {
                None => found,
                Some(previous) => previous.intersection(&found).cloned().collect(),
            });
        }
        Ok(allowed.unwrap_or_default())
    }

    /// Concepts whose label contains `query`, preferred matches first. An empty query lists
    /// concepts in id order.
    pub fn concept_search(&self, query: &str, limit: usize) -> Result<Vec<OverlayConcept>> {
        let q = query.trim().to_lowercase();
        let pattern = format!("%{}%", like_escape(&q));
        let prefix = format!("{}%", like_escape(&q));
        let mut stmt = self.conn.prepare_cached(
            "SELECT e.entity_id, e.scheme_id, s.title, e.canonical_uri, e.status,
                    (SELECT l.label FROM concept_labels l
                      WHERE l.entity_id = e.entity_id AND lower(l.label) LIKE ?1 ESCAPE '\\'
                      ORDER BY l.kind = 'pref' DESC, lower(l.label) LIKE ?2 ESCAPE '\\' DESC, l.label_id
                      LIMIT 1) AS hit
               FROM entities e LEFT JOIN schemes s ON s.scheme_id = e.scheme_id
              WHERE e.entity_kind = 'concept' AND (?3 = '' OR hit IS NOT NULL)
              ORDER BY hit IS NOT NULL AND lower(hit) LIKE ?2 ESCAPE '\\' DESC, e.entity_id
              LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(params![pattern, prefix, q, limit as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        rows.into_iter()
            .map(|(entity_id, scheme_id, scheme_title, uri, status, hit)| {
                let labels = self.labels_of(&entity_id)?;
                let matched_label = hit.filter(|hit| {
                    labels
                        .iter()
                        .find(|l| l.kind == "pref")
                        .is_none_or(|pref| &pref.label != hit)
                });
                Ok(OverlayConcept {
                    redirects_out: self.redirects(&entity_id, true)?,
                    labels,
                    entity_id,
                    scheme_id,
                    scheme_title,
                    uri,
                    status,
                    matched_label,
                })
            })
            .collect()
    }

    /// Inferred edges of one predicate between notes, for drawing in a relation view.
    /// `truncated` is true when more rows exist than `limit`.
    pub fn inferred_edges(&self, predicate: &str, limit: usize) -> Result<InferredEdges> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.path, t.path, i.depth, i.rule_kind, i.derivation_json
               FROM cache_inferred_edges i
               JOIN files s ON s.file_id = i.source_entity_id
               JOIN files t ON t.file_id = i.target_entity_id
              WHERE i.predicate = ?1
              ORDER BY s.path, t.path, i.rule_kind, i.rule_id
              LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![predicate, limit as i64 + 1], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let truncated = rows.len() > limit;
        let mut paths: HashMap<String, Option<String>> = HashMap::new();
        let mut path_of = |id: &str| -> Result<Option<String>> {
            if let Some(known) = paths.get(id) {
                return Ok(known.clone());
            }
            let path = self
                .conn
                .query_row("SELECT path FROM files WHERE file_id = ?1", [id], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?;
            paths.insert(id.to_string(), path.clone());
            Ok(path)
        };
        let mut edges = Vec::new();
        for (source_path, target_path, depth, rule_kind, derivation) in rows.into_iter().take(limit)
        {
            let mut via = Vec::new();
            if let Ok(value) = serde_json::from_str::<Value>(&derivation) {
                let ids: Vec<String> = if let Some(via) = value.get("via") {
                    // One stored edge, or a list in walk order for chains and derived rules.
                    let edges: Vec<&Value> = match via {
                        Value::Array(items) => items.iter().collect(),
                        single => vec![single],
                    };
                    let mut ids: Vec<String> = Vec::new();
                    for edge in edges {
                        for key in ["source", "target"] {
                            if let Some(id) = edge.get(key).and_then(Value::as_str)
                                && ids.last().map(String::as_str) != Some(id)
                            {
                                ids.push(id.to_string());
                            }
                        }
                    }
                    ids
                } else {
                    value
                        .get("path")
                        .and_then(Value::as_array)
                        .map(|path| {
                            path.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default()
                };
                for id in ids {
                    if let Some(path) = path_of(&id)? {
                        via.push(path);
                    }
                }
            }
            edges.push(InferredEdgeRow {
                predicate: predicate.to_string(),
                source_path,
                target_path,
                depth,
                rule_kind,
                via,
            });
        }
        Ok(InferredEdges { edges, truncated })
    }

    /// Badges for up to 200 note paths, in the order asked. A note with nothing to add, or
    /// not indexed, is left out.
    pub fn note_badges(&self, paths: &[String]) -> Result<Vec<NoteBadge>> {
        let mut out = Vec::new();
        for path in paths.iter().take(MAX_OVERLAY_ROWS) {
            let Some((file_id, status)) = self
                .conn
                .query_row(
                    "SELECT f.file_id, COALESCE(e.status, 'active') FROM files f
                       LEFT JOIN entities e ON e.entity_id = f.file_id WHERE f.path = ?1",
                    [path],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
            else {
                continue;
            };
            let labels: Vec<String> = {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT label FROM concept_labels
                      WHERE entity_id = ?1 AND origin <> 'frontmatter' AND kind <> 'hidden'
                      ORDER BY kind = 'pref' DESC, label_id LIMIT 5",
                )?;
                stmt.query_map([&file_id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            let redirect = self
                .redirects(&file_id, true)?
                .into_iter()
                .find(|redirect| redirect.other.path.is_some());
            if status == "active" && labels.is_empty() && redirect.is_none() {
                continue;
            }
            out.push(NoteBadge {
                path: path.clone(),
                status,
                redirect_kind: redirect.as_ref().map(|r| r.kind.clone()),
                redirect: redirect.map(|r| r.other),
                labels,
            });
        }
        Ok(out)
    }

    fn labels_of(&self, entity_id: &str) -> Result<Vec<OverlayLabel>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT label, lang, kind, scope_note, origin FROM concept_labels
              WHERE entity_id = ?1
              ORDER BY kind = 'pref' DESC, kind, lang, label, label_id",
        )?;
        let rows = stmt.query_map([entity_id], |r| {
            Ok(OverlayLabel {
                label: r.get(0)?,
                lang: r.get(1)?,
                kind: r.get(2)?,
                scope_note: r.get(3)?,
                origin: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn redirects(&self, entity_id: &str, outgoing: bool) -> Result<Vec<OverlayRedirect>> {
        let sql = if outgoing {
            "SELECT new_entity_id, kind, effective_year FROM entity_redirects
              WHERE old_entity_id = ?1 ORDER BY kind, new_entity_id"
        } else {
            "SELECT old_entity_id, kind, effective_year FROM entity_redirects
              WHERE new_entity_id = ?1 ORDER BY kind, old_entity_id"
        };
        let mut stmt = self.conn.prepare_cached(sql)?;
        let rows = stmt
            .query_map([entity_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        rows.into_iter()
            .map(|(other, kind, effective_year)| {
                Ok(OverlayRedirect {
                    other: self.entity_ref(&other)?,
                    kind,
                    effective_year,
                })
            })
            .collect()
    }

    fn inferred_for(&self, file_id: &str) -> Result<(Vec<OverlayInferredEdge>, bool)> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT predicate, source_entity_id, target_entity_id, depth, rule_kind, rule_id,
                    derivation_json
               FROM cache_inferred_edges
              WHERE source_entity_id = ?1 OR target_entity_id = ?1
              ORDER BY predicate, depth, source_entity_id, target_entity_id, rule_kind, rule_id
              LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![file_id, MAX_OVERLAY_ROWS as i64 + 1], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let truncated = rows.len() > MAX_OVERLAY_ROWS;
        let edges = rows
            .into_iter()
            .take(MAX_OVERLAY_ROWS)
            .map(
                |(predicate, source, target, depth, rule_kind, rule_id, derivation)| {
                    let (direction, other) = if source == file_id {
                        (OverlayDirection::Out, target)
                    } else {
                        (OverlayDirection::In, source)
                    };
                    Ok(OverlayInferredEdge {
                        trace: self.trace_steps(&derivation)?,
                        other: self.entity_ref(&other)?,
                        predicate,
                        direction,
                        depth,
                        rule_kind,
                        rule_id,
                    })
                },
            )
            .collect::<Result<Vec<_>>>()?;
        Ok((edges, truncated))
    }

    /// The stored edges an inference followed. A derivation this reader does not understand
    /// gives an empty trace, never an error: the row itself is still true.
    fn trace_steps(&self, derivation: &str) -> Result<Vec<OverlayTraceStep>> {
        let Ok(value) = serde_json::from_str::<Value>(derivation) else {
            return Ok(Vec::new());
        };
        let step = |predicate: &str, source: &str, target: &str| -> Result<OverlayTraceStep> {
            Ok(OverlayTraceStep {
                predicate: predicate.to_string(),
                source: self.entity_ref(source)?,
                target: self.entity_ref(target)?,
            })
        };
        if let Some(via) = value.get("via") {
            // One stored edge for symmetric, inverse and sub-property rows; a list of them,
            // in walk order, for chains and derived-edge rules (A003).
            let edges: Vec<&Value> = match via {
                Value::Array(items) => items.iter().collect(),
                single => vec![single],
            };
            let mut steps = Vec::new();
            for edge in edges {
                let text = |key: &str| edge.get(key).and_then(Value::as_str);
                match (text("predicate"), text("source"), text("target")) {
                    (Some(p), Some(s), Some(t)) => steps.push(step(p, s, t)?),
                    _ => return Ok(Vec::new()),
                }
            }
            return Ok(steps);
        }
        let predicate = value.get("predicate").and_then(Value::as_str);
        let path: Option<Vec<&str>> = value
            .get("path")
            .and_then(Value::as_array)
            .map(|path| path.iter().filter_map(Value::as_str).collect());
        match (predicate, path) {
            (Some(predicate), Some(path)) => path
                .windows(2)
                .map(|pair| step(predicate, pair[0], pair[1]))
                .collect(),
            _ => Ok(Vec::new()),
        }
    }

    /// The relations of one note that carry qualifiers. Markdown qualifiers join on the
    /// edge; catalog and pack qualifiers join on the assertion key.
    fn assertions_of(&self, path: &str) -> Result<Vec<OverlayAssertion>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT e.edge_id, e.predicate, COALESCE(t.path, u.target_path, e.target_raw),
                    q.key, q.value_type, q.value_text, q.value_num, q.value_int, q.origin
               FROM relation_edges e
               JOIN files s ON s.file_id = e.source_file_id
               LEFT JOIN files t ON t.file_id = e.target_file_id
               LEFT JOIN relation_edge_unavailable_targets u ON u.edge_id = e.edge_id
               JOIN assertion_qualifiers q
                 ON q.edge_id = e.edge_id
                 OR (q.edge_id IS NULL AND e.assertion_key IS NOT NULL
                     AND q.assertion_key = e.assertion_key)
              WHERE s.path = ?1 AND e.origin IN ('authored', 'both')
              ORDER BY e.byte_start, e.edge_id, q.qual_id
              LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![path, 20 * MAX_OVERLAY_ROWS as i64], |r| {
            let value_type: String = r.get(4)?;
            let value = match value_type.as_str() {
                "unset" => None,
                _ => r
                    .get::<_, Option<String>>(5)?
                    .or(r.get::<_, Option<i64>>(7)?.map(|n| n.to_string()))
                    .or(r.get::<_, Option<f64>>(6)?.map(|n| n.to_string())),
            };
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                OverlayQualifier {
                    key: r.get(3)?,
                    value_type,
                    value,
                    origin: r.get(8)?,
                },
            ))
        })?;
        let mut out: Vec<(i64, OverlayAssertion)> = Vec::new();
        for row in rows {
            let (edge_id, predicate, target, qualifier) = row?;
            match out.last_mut() {
                Some((id, assertion)) if *id == edge_id => assertion.qualifiers.push(qualifier),
                _ => out.push((
                    edge_id,
                    OverlayAssertion {
                        predicate,
                        target,
                        qualifiers: vec![qualifier],
                    },
                )),
            }
        }
        Ok(out.into_iter().map(|(_, assertion)| assertion).collect())
    }

    /// A display reference for an entity id. An id with no entity row (a trace can outlive
    /// a note for one sync) shows as itself.
    fn entity_ref(&self, entity_id: &str) -> Result<OverlayEntityRef> {
        let row = self
            .conn
            .query_row(
                "SELECT e.entity_kind, f.path, f.title FROM entities e
                   LEFT JOIN files f ON f.file_id = e.file_id WHERE e.entity_id = ?1",
                [entity_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((kind, path, file_title)) = row else {
            return Ok(OverlayEntityRef {
                entity_id: entity_id.to_string(),
                kind: "reference".to_string(),
                path: None,
                title: entity_id.to_string(),
            });
        };
        let title = match file_title {
            Some(title) => title,
            None => self
                .conn
                .query_row(
                    "SELECT label FROM concept_labels WHERE entity_id = ?1
                      ORDER BY kind = 'pref' DESC, lang = '' DESC, label_id LIMIT 1",
                    [entity_id],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or_else(|| entity_id.to_string()),
        };
        Ok(OverlayEntityRef {
            entity_id: entity_id.to_string(),
            kind,
            path,
            title,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const PREDICATES: &str = r#"{"peer":{"symmetric":true},"part":{"transitive":true,"max_depth":3},"up":{"inverse":"down"}}"#;

    fn setup(
        notes: &[(&str, &str)],
        declared: &[(&str, &str)],
    ) -> (tempfile::TempDir, tempfile::TempDir, Index) {
        let vault_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(vault_dir.path().join(".notes-app/schemes")).unwrap();
        fs::create_dir_all(vault_dir.path().join(".notes-app/concepts")).unwrap();
        fs::write(
            vault_dir.path().join(".notes-app/predicates.json"),
            PREDICATES,
        )
        .unwrap();
        for (path, text) in declared {
            fs::write(vault_dir.path().join(".notes-app").join(path), text).unwrap();
        }
        for (path, text) in notes {
            fs::write(vault_dir.path().join(path), text).unwrap();
        }
        let index_dir = tempfile::tempdir().unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        (vault_dir, index_dir, index)
    }

    fn overlay(index: &Index, path: &str) -> NoteOverlay {
        IndexReader::borrowed(&index.conn)
            .note_overlay(path)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn a_plain_note_has_only_its_own_labels() {
        let vault_dir = tempfile::tempdir().unwrap();
        fs::write(
            vault_dir.path().join("Alpha.md"),
            "---\naliases: [A1]\n---\nBody [[Beta]]\n",
        )
        .unwrap();
        fs::write(vault_dir.path().join("Beta.md"), "Body\n").unwrap();
        let index_dir = tempfile::tempdir().unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        let overlay = overlay(&index, "Alpha.md");
        assert_eq!(overlay.status, "active");
        assert!(overlay.labels.iter().all(|l| l.origin == "frontmatter"));
        assert_eq!(overlay.labels.len(), 2);
        assert!(overlay.redirects_out.is_empty() && overlay.redirects_in.is_empty());
        assert!(overlay.inferred.is_empty() && overlay.assertions.is_empty());
        let reader = IndexReader::borrowed(&index.conn);
        assert!(reader.note_overlay("Missing.md").unwrap().is_none());
        assert!(reader.concept_search("", 10).unwrap().is_empty());
    }

    #[test]
    fn inferred_edges_come_with_a_trace_from_both_ends() {
        let (_v, _i, index) = setup(
            &[
                ("A.md", "---\npart: \"[[B]]\"\npeer: \"[[D]]\"\n---\nx\n"),
                ("B.md", "---\npart: \"[[C]]\"\n---\nx\n"),
                ("C.md", "x\n"),
                ("D.md", "x\n"),
            ],
            &[],
        );
        let a = overlay(&index, "A.md");
        let transitive = a
            .inferred
            .iter()
            .find(|e| e.rule_kind == "transitive")
            .unwrap();
        assert_eq!(transitive.direction, OverlayDirection::Out);
        assert_eq!(transitive.other.path.as_deref(), Some("C.md"));
        assert_eq!(transitive.depth, 2);
        let path: Vec<_> = transitive
            .trace
            .iter()
            .map(|s| (s.source.title.as_str(), s.target.title.as_str()))
            .collect();
        assert_eq!(path, [("A", "B"), ("B", "C")]);
        // The other end of the same row sees it as incoming.
        let c = overlay(&index, "C.md");
        let incoming = c
            .inferred
            .iter()
            .find(|e| e.rule_kind == "transitive")
            .unwrap();
        assert_eq!(incoming.direction, OverlayDirection::In);
        assert_eq!(incoming.other.path.as_deref(), Some("A.md"));
        // A symmetric row has a one-step trace through the stored edge.
        let d = overlay(&index, "D.md");
        let symmetric = d
            .inferred
            .iter()
            .find(|e| e.rule_kind == "symmetric")
            .unwrap();
        assert_eq!(symmetric.trace.len(), 1);
        assert_eq!(symmetric.trace[0].source.path.as_deref(), Some("A.md"));
    }

    #[test]
    fn a_chain_or_derived_edge_trace_lists_every_stored_edge_it_walked() {
        let (vault_dir, _i, mut index) = setup(
            &[
                ("A.md", "---\npart: \"[[B]]\"\n---\nx\n"),
                ("B.md", "---\npart: \"[[C]]\"\n---\nx\n"),
                ("C.md", "x\n"),
            ],
            &[],
        );
        fs::create_dir_all(vault_dir.path().join(".notes-app/rules")).unwrap();
        fs::write(
            vault_dir.path().join(".notes-app/rules/10-edges.toml"),
            "[[derive_edge]]\nid='hop'\npredicate='two_hop'\nchain=['part','part']\n",
        )
        .unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        let a = overlay(&index, "A.md");
        let hop = a
            .inferred
            .iter()
            .find(|e| e.rule_kind == "derived_rule")
            .unwrap();
        let path: Vec<_> = hop
            .trace
            .iter()
            .map(|s| {
                (
                    s.predicate.as_str(),
                    s.source.title.as_str(),
                    s.target.title.as_str(),
                )
            })
            .collect();
        assert_eq!(path, [("part", "A", "B"), ("part", "B", "C")]);
    }

    #[test]
    fn a_trace_that_is_not_understood_is_empty_not_an_error() {
        let (_v, _i, index) = setup(
            &[("A.md", "---\npeer: \"[[B]]\"\n---\nx\n"), ("B.md", "x\n")],
            &[],
        );
        index
            .conn
            .execute(
                "UPDATE cache_inferred_edges SET derivation_json = '{\"rule\":\"future\"}'",
                [],
            )
            .unwrap();
        let a = overlay(&index, "B.md");
        assert_eq!(a.inferred.len(), 1);
        assert!(a.inferred[0].trace.is_empty());
    }

    #[test]
    fn qualifiers_attach_to_the_relation_they_sit_beside() {
        let (_v, _i, index) = setup(
            &[
                ("A.md", "- part:: [[B]]\n  - since:: 2020\n- up:: [[B]]\n"),
                ("B.md", "x\n"),
            ],
            &[],
        );
        let a = overlay(&index, "A.md");
        assert_eq!(a.assertions.len(), 1, "{:?}", a.assertions);
        assert_eq!(a.assertions[0].predicate, "part");
        assert_eq!(a.assertions[0].target, "B.md");
        assert_eq!(a.assertions[0].qualifiers[0].key, "since");
        assert_eq!(a.assertions[0].qualifiers[0].value.as_deref(), Some("2020"));
        assert_eq!(a.assertions[0].qualifiers[0].origin, "child_block");
        // A catalog qualifier on the same assertion key is listed beside it.
        let key: String = index
            .conn
            .query_row(
                "SELECT assertion_key FROM relation_edges WHERE predicate = 'part'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        index
            .conn
            .execute(
                "INSERT INTO assertion_qualifiers(assertion_key, edge_id, key, value_text, value_type, origin)
                 VALUES(?1, NULL, 'source', 'ledger', 'text', 'catalog')",
                [&key],
            )
            .unwrap();
        let a = overlay(&index, "A.md");
        let origins: Vec<_> = a.assertions[0]
            .qualifiers
            .iter()
            .map(|q| q.origin.as_str())
            .collect();
        assert_eq!(origins, ["child_block", "catalog"]);
    }

    #[test]
    fn declared_concepts_are_found_by_any_label_and_show_their_redirect() {
        let (_v, _i, index) = setup(
            &[("A.md", "x\n")],
            &[
                ("schemes/topics.json", r#"{"title":"Topics"}"#),
                (
                    "concepts/topics.ndjson",
                    concat!(
                        r#"{"id":"old","status":"merged","labels":[{"label":"Old name"}],"redirects":[{"to":"new","kind":"merged_into","effective_year":2020}]}"#,
                        "\n",
                        r#"{"id":"new","labels":[{"label":"Current name"},{"label":"Nickname","kind":"alt"}]}"#,
                        "\n"
                    ),
                ),
            ],
        );
        let reader = IndexReader::borrowed(&index.conn);
        let hits = reader.concept_search("nick", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entity_id, "concept:topics:new");
        assert_eq!(hits[0].matched_label.as_deref(), Some("Nickname"));
        assert_eq!(hits[0].scheme_title.as_deref(), Some("Topics"));
        let old = reader.concept_search("old", 10).unwrap();
        assert_eq!(old[0].status, "merged");
        assert_eq!(old[0].matched_label, None);
        assert_eq!(old[0].redirects_out[0].other.title, "Current name");
        assert_eq!(old[0].redirects_out[0].effective_year, Some(2020));
        assert_eq!(reader.concept_search("", 10).unwrap().len(), 2);
        assert!(reader.concept_search("zzz", 10).unwrap().is_empty());
    }

    #[test]
    fn inferred_edges_list_one_predicate_between_notes() {
        let (_v, _i, index) = setup(
            &[
                ("A.md", "---\npart: \"[[B]]\"\npeer: \"[[D]]\"\n---\nx\n"),
                ("B.md", "---\npart: \"[[C]]\"\n---\nx\n"),
                ("C.md", "x\n"),
                ("D.md", "x\n"),
            ],
            &[],
        );
        let reader = IndexReader::borrowed(&index.conn);
        let InferredEdges {
            edges: rows,
            truncated,
        } = reader.inferred_edges("part", 10).unwrap();
        assert!(!truncated);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].source_path.as_str(), rows[0].target_path.as_str()),
            ("A.md", "C.md")
        );
        assert_eq!(rows[0].depth, 2);
        assert_eq!(rows[0].via, ["A.md", "B.md", "C.md"]);
        let peer = reader.inferred_edges("peer", 10).unwrap().edges;
        assert_eq!(peer[0].via, ["A.md", "D.md"]);
        assert_eq!(peer[0].source_path, "D.md");
        assert!(
            reader
                .inferred_edges("nothing", 10)
                .unwrap()
                .edges
                .is_empty()
        );
        // A limit smaller than the rows says so instead of dropping silently.
        assert!(reader.inferred_edges("part", 0).unwrap().truncated);
    }

    #[test]
    fn badges_cover_status_redirects_and_extra_labels_only() {
        let (_v, _i, index) = setup(&[("A.md", "x\n"), ("B.md", "x\n"), ("C.md", "x\n")], &[]);
        let id = |path: &str| -> String {
            index
                .conn
                .query_row("SELECT file_id FROM files WHERE path = ?1", [path], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        let reader = IndexReader::borrowed(&index.conn);
        let all = ["A.md", "B.md", "C.md", "Missing.md"].map(String::from);
        assert!(reader.note_badges(&all).unwrap().is_empty());
        let (a, b) = (id("A.md"), id("B.md"));
        index
            .conn
            .execute(
                "UPDATE entities SET status = 'merged' WHERE entity_id = ?1",
                [&a],
            )
            .unwrap();
        index
            .conn
            .execute(
                "INSERT INTO entity_redirects(old_entity_id, new_entity_id, kind) VALUES(?1, ?2, 'merged_into')",
                [&a, &b],
            )
            .unwrap();
        index
            .conn
            .execute(
                "INSERT INTO concept_labels(entity_id, label, lang, kind, origin) VALUES(?1, 'Nick', '', 'alt', 'catalog'), (?1, 'Typo', '', 'hidden', 'catalog')",
                [&id("C.md")],
            )
            .unwrap();
        let badges = reader.note_badges(&all).unwrap();
        assert_eq!(badges.len(), 2, "{badges:?}");
        assert_eq!(badges[0].path, "A.md");
        assert_eq!(badges[0].status, "merged");
        assert_eq!(
            badges[0].redirect.as_ref().unwrap().path.as_deref(),
            Some("B.md")
        );
        assert_eq!(badges[0].redirect_kind.as_deref(), Some("merged_into"));
        assert_eq!(badges[1].path, "C.md");
        assert_eq!(badges[1].labels, ["Nick"], "hidden labels are not shown");
    }

    #[test]
    fn link_suggestions_also_match_scheme_and_catalog_labels_of_a_note() {
        let (_v, _i, index) = setup(&[("Alpha.md", "x\n"), ("Beta.md", "x\n")], &[]);
        let id: String = index
            .conn
            .query_row(
                "SELECT file_id FROM files WHERE path = 'Beta.md'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let reader = IndexReader::borrowed(&index.conn);
        assert!(reader.suggest_links("nick", 10).unwrap().is_empty());
        index
            .conn
            .execute(
                "INSERT INTO concept_labels(entity_id, label, lang, kind, origin) VALUES(?1, 'Nickname', '', 'alt', 'catalog')",
                [&id],
            )
            .unwrap();
        let found = reader.suggest_links("nick", 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "Beta.md");
        assert_eq!(found[0].alias.as_deref(), Some("Nickname"));
        // The note's own title still finds it the usual way.
        assert_eq!(reader.suggest_links("bet", 10).unwrap()[0].alias, None);
    }

    #[test]
    fn inferred_edges_list_the_notes_a_chain_walked() {
        let (vault_dir, _i, mut index) = setup(
            &[
                ("A.md", "---\npart: \"[[B]]\"\n---\nx\n"),
                ("B.md", "---\npart: \"[[C]]\"\n---\nx\n"),
                ("C.md", "x\n"),
            ],
            &[],
        );
        fs::create_dir_all(vault_dir.path().join(".notes-app/rules")).unwrap();
        fs::write(
            vault_dir.path().join(".notes-app/rules/10-edges.toml"),
            "[[derive_edge]]\nid='hop'\npredicate='two_hop'\nchain=['part','part']\n",
        )
        .unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        let rows = IndexReader::borrowed(&index.conn)
            .inferred_edges("two_hop", 10)
            .unwrap()
            .edges;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].via, ["A.md", "B.md", "C.md"]);
    }
}

/// Whether the qualifiers a rule propagated (`{key: [{"type","value"}]}`, docs/adr/A003)
/// satisfy every filter.
fn propagated_qualifiers_match(
    propagated: Option<&str>,
    filters: &[crate::views::ViewQualifierFilter],
) -> bool {
    let Some(Ok(Value::Object(map))) = propagated.map(serde_json::from_str::<Value>) else {
        return false;
    };
    filters.iter().all(|filter| {
        let Some(Value::Array(values)) = map.get(&filter.key) else {
            return false;
        };
        match &filter.equals {
            None => !values.is_empty(),
            Some(wanted) => values.iter().any(|entry| match entry.get("value") {
                Some(Value::String(text)) => text == wanted,
                Some(other) => {
                    let rendered = other.to_string();
                    rendered == *wanted
                }
                None => false,
            }),
        }
    })
}
