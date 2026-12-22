//! IndexReader: the D80 extraction preview of inherited values and promoted edges.

use super::*;

/// One inherited authored value shown in the D80 preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ExtractInheritedValue {
    pub key: String,
    pub value_type: PropertyType,
    #[ts(type = "unknown | null")]
    pub value: Option<Value>,
    /// `None` is the file root.
    pub source_block_id: Option<String>,
    pub inheritance_depth: u32,
    /// App-stored values cannot be written as Markdown properties, so they are shown only.
    pub carriable: bool,
}

/// A promoted edge whose scope selector no longer matches once the block is its own note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ExtractLostPromotedEdge {
    pub predicate: String,
    pub target_text: String,
    pub block_id: String,
}

/// What the index says about the scope the extracted block leaves.
#[derive(Debug, Clone, Default)]
pub(crate) struct ExtractScopePreview {
    pub inherited: Vec<ExtractInheritedValue>,
    pub carry_over: Vec<String>,
    pub lost_promoted_edges: Vec<ExtractLostPromotedEdge>,
}

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    /// Lists what the extracted block loses by leaving its ancestor scopes (REQ-PAT-09):
    /// authored values it inherits, and promoted edges inside its subtree whose selector
    /// no longer matches once the new note holds only the subtree, its own values, the
    /// values in `carry_over`, and `title` as its top heading. Nothing is written.
    pub(crate) fn extract_scope_preview(
        &self,
        vault: &Vault,
        block_id: &str,
        title: &str,
        carry_over: &[String],
    ) -> Result<ExtractScopePreview> {
        let location = self
            .block_location(block_id)?
            .ok_or_else(|| Error::BlockGone(format!("Block '{block_id}' is not indexed.")))?;
        let (root, root_kind, root_heading): (String, String, Option<String>) = self
            .conn
            .query_row(
                "SELECT b.block_id,b.kind,b.heading_path FROM block_resolution r
                 JOIN blocks b ON b.block_id=r.block_id WHERE r.ref_id=?1 LIMIT 1",
                [block_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| Error::BlockGone(format!("Block '{block_id}' is not indexed.")))?;
        let subtree = {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT block_id FROM block_ancestry WHERE ancestor_id=?1")?;
            stmt.query_map([&root], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<HashSet<_>>>()?
        };

        let mut inherited = self
            .effective_properties(block_id)?
            .into_iter()
            .filter(|property| {
                !matches!(
                    property.origin,
                    PropertyOrigin::Default | PropertyOrigin::Virtual
                ) && !property.conflicted
                    && property.inheritance_depth > 0
                    && property
                        .value
                        .as_ref()
                        .is_some_and(|value| !value.is_null())
                    && !property
                        .source_block_id
                        .as_ref()
                        .is_some_and(|id| subtree.contains(id))
            })
            .map(|property| ExtractInheritedValue {
                carriable: property.origin != PropertyOrigin::Catalog,
                key: property.key,
                value_type: property.value_type,
                value: property.value,
                source_block_id: property.source_block_id,
                inheritance_depth: property.inheritance_depth,
            })
            .collect::<Vec<_>>();
        inherited.sort_by(|left, right| {
            left.inheritance_depth
                .cmp(&right.inheritance_depth)
                .then_with(|| left.key.to_lowercase().cmp(&right.key.to_lowercase()))
        });

        let mut carried = Vec::<String>::new();
        for key in carry_over {
            let value = inherited
                .iter()
                .find(|value| value.carriable && value.key.eq_ignore_ascii_case(key))
                .ok_or_else(|| {
                    Error::UnsafePatch(format!(
                        "'{key}' is not an inherited value that can be carried over"
                    ))
                })?;
            if !carried
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&value.key))
            {
                carried.push(value.key.clone());
            }
        }

        let lost_promoted_edges = self.lost_promoted_edges(
            vault,
            &location.path,
            &subtree,
            &root_kind,
            root_heading,
            title,
            &carried,
        )?;
        Ok(ExtractScopePreview {
            inherited,
            carry_over: carried,
            lost_promoted_edges,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn lost_promoted_edges(
        &self,
        vault: &Vault,
        source_path: &str,
        subtree: &HashSet<String>,
        root_kind: &str,
        root_heading: Option<String>,
        title: &str,
        carried: &[String],
    ) -> Result<Vec<ExtractLostPromotedEdge>> {
        let registry = crate::predicates::PredicateRegistry::load(vault.root())
            .map_err(|error| Error::Catalog(error.to_string()))?;
        let edges = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT e.predicate,e.target_text,e.block_id,
                        (SELECT h.heading_path FROM block_ancestry a
                           JOIN blocks h ON h.block_id=a.ancestor_id
                          WHERE a.block_id=e.block_id AND h.kind='heading'
                            AND h.heading_path IS NOT NULL
                          ORDER BY a.depth LIMIT 1)
                   FROM cache_promoted_edges e
                  WHERE e.source_node=(SELECT file_id FROM files WHERE path=?1)
                    AND e.block_id IS NOT NULL
                  ORDER BY e.byte_start,e.predicate",
            )?;
            stmt.query_map([source_path], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let root_depth = root_heading
            .as_deref()
            .map_or(0, |path| path.split('#').count());
        let today = local_today();
        let mut lost = Vec::new();
        let mut seen = HashSet::new();
        for (predicate, target_text, holder, heading_path) in edges {
            if !subtree.contains(&holder) {
                continue;
            }
            let Some(definition) = registry.definitions.get(&predicate) else {
                continue;
            };
            if !seen.insert((predicate.clone(), target_text.clone(), holder.clone())) {
                continue;
            }
            // What the holder still sees in the new note.
            let mut properties = BTreeMap::new();
            for property in self.resolve_block_properties(&holder, false)? {
                let kept = property.origin == PropertyOrigin::Default
                    || property
                        .source_block_id
                        .as_ref()
                        .is_some_and(|id| subtree.contains(id))
                    || carried
                        .iter()
                        .any(|key| key.eq_ignore_ascii_case(&property.key));
                if kept
                    && !property.conflicted
                    && let Some(value) = &property.value
                {
                    properties.insert(property.key.clone(), FormulaValue::from_json(value));
                }
            }
            let mut headings = Vec::<String>::new();
            if root_kind == "heading" {
                headings.push(title.to_string());
                headings.extend(
                    heading_path
                        .as_deref()
                        .into_iter()
                        .flat_map(|path| path.split('#'))
                        .skip(root_depth)
                        .map(str::to_string),
                );
            }
            let still = definition.promote.iter().any(|selector| match selector {
                crate::predicates::PromotionSelector::Where { expression } => {
                    let mut engine = FormulaEngine::default();
                    engine.insert("promotion_scope", expression).is_ok()
                        && engine
                            .evaluate(
                                "promotion_scope",
                                &FormulaData {
                                    entity_id: holder.clone(),
                                    properties: properties.clone(),
                                    today: today.clone(),
                                    ..FormulaData::default()
                                },
                            )
                            .is_ok_and(|result| result.value == FormulaValue::Bool(true))
                }
                crate::predicates::PromotionSelector::Heading { heading } => headings
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(heading.as_str())),
            });
            if !still {
                lost.push(ExtractLostPromotedEdge {
                    predicate,
                    target_text,
                    block_id: holder,
                });
            }
        }
        Ok(lost)
    }
}
