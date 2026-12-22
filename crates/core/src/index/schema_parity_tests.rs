//! How far the live index schema is from `docs/contracts/schema.sql` (REQ-STO-25;
//! docs/adr/A014). The two are allowed to differ only where this file says so. A new
//! difference, or a closed one, fails the test, so the list below is always the real gap.

use super::*;
use std::collections::BTreeMap;

fn shape(conn: &Connection) -> BTreeMap<String, Vec<String>> {
    let names: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type IN ('table','view')
               AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'note_fts%' ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    names
        .into_iter()
        .map(|name| {
            let columns = conn
                .prepare(&format!("PRAGMA table_xinfo({name})"))
                .unwrap()
                .query_map([], |r| r.get::<_, String>(1))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            (name, columns)
        })
        .collect()
}

/// Names the contract has and the live index lacks, and the reverse, one line per table.
fn differences() -> Vec<String> {
    let live = Connection::open_in_memory().unwrap();
    live.execute_batch(SCHEMA).unwrap();
    let contract = Connection::open_in_memory().unwrap();
    contract
        .execute_batch(include_str!("../../../../docs/contracts/schema.sql"))
        .unwrap();
    let (live, contract) = (shape(&live), shape(&contract));
    let mut out = Vec::new();
    for (name, wanted) in &contract {
        match live.get(name) {
            None => out.push(format!("{name}: absent from the live index")),
            Some(have) => {
                let missing: Vec<_> = wanted.iter().filter(|c| !have.contains(c)).collect();
                let extra: Vec<_> = have.iter().filter(|c| !wanted.contains(c)).collect();
                if !missing.is_empty() || !extra.is_empty() {
                    out.push(format!(
                        "{name}: contract-only {missing:?}, live-only {extra:?}"
                    ));
                }
            }
        }
    }
    out
}

/// Every difference left, and why (docs/adr/A014). Closing one means deleting its line.
const KNOWN: &str = "\
block_resolution: contract-only [\"query_id\", \"canonical_id\", \"file_path\", \"byte_start\", \"byte_end\"], live-only [\"ref_id\", \"block_id\"]
blocks: contract-only [\"heading_level\", \"authored_anchor\", \"task_counts\"], live-only [\"line_start\", \"line_end\", \"anchor\", \"anchor_status\", \"match_own\", \"match_span\", \"identity_key\"]
combining_scope_diagnostics: absent from the live index
effective_extreme_properties: contract-only [\"file_id\", \"scope_id\", \"merge_mode\", \"value_int\", \"source_scope_id\", \"depth\", \"status\"], live-only [\"target_id\", \"value_json\", \"source_block_id\", \"inheritance_depth\", \"has_conflict\"]
effective_list_properties: contract-only [\"file_id\", \"scope_id\", \"merge_mode\", \"source_scope_id\", \"depth\", \"status\"], live-only [\"target_id\", \"value_type\", \"value_num\", \"value_json\", \"source_block_id\", \"inheritance_depth\", \"has_conflict\"]
effective_properties: contract-only [\"file_id\", \"scope_id\", \"value_int\", \"source_scope_id\", \"depth\", \"axis\", \"status\"], live-only [\"target_id\", \"value_json\", \"source_block_id\", \"inheritance_depth\", \"has_conflict\", \"limit_exceeded\"]
effective_properties_override: contract-only [\"file_id\", \"scope_id\", \"value_int\", \"source_scope_id\", \"depth\", \"axis\", \"status\"], live-only [\"target_id\", \"value_json\", \"source_block_id\", \"inheritance_depth\", \"has_conflict\"]
file_effective_properties: absent from the live index
files: contract-only [\"content_hash\", \"revision\", \"line_ending\"], live-only [\"fts_rowid\", \"size\", \"hash\", \"title_key\", \"lossy\", \"frontmatter_raw\", \"frontmatter_json\"]
links: contract-only [\"target_file_id\", \"target_anchor\", \"is_embed\"], live-only [\"kind\", \"line\", \"wiki\"]
merge_walk: absent from the live index
note_link_metrics: absent from the live index
properties: contract-only [\"prop_id\"], live-only [\"property_id\", \"block_id\", \"value_json\", \"conflict\", \"conflict_kind\"]
scope_ancestry: absent from the live index
scope_key_status: absent from the live index";

#[test]
fn the_live_schema_differs_from_the_contract_only_where_a014_says() {
    let found = differences().join("\n");
    assert_eq!(
        found, KNOWN,
        "the live index and docs/contracts/schema.sql differ in a way docs/adr/A014 does not list"
    );
}
