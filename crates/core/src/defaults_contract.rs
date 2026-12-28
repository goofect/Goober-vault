//! `docs/contracts/defaults.toml` is the machine-readable copy of the roadmap's shipped
//! defaults (section 11). These tests fail when a constant compiled into the core drifts
//! from it, so the file and the code cannot disagree quietly.

use crate::collab::{BACKOFF_BASE_MS, BACKOFF_CAP_MS, BACKOFF_FACTOR, BACKOFF_JITTER};
use crate::formula::{MAX_BYTES, MAX_CELL_SCAN, MAX_DEPTH, MAX_FILTERS, MAX_NODES};
use crate::predicates::{CyclePolicy, PredicateRegistry};

fn defaults() -> toml::Table {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contracts/defaults.toml");
    std::fs::read_to_string(path)
        .expect("docs/contracts/defaults.toml exists")
        .parse()
        .expect("defaults.toml is valid TOML")
}

fn int(table: &toml::Table, section: &str, key: &str) -> i64 {
    table[section][key]
        .as_integer()
        .unwrap_or_else(|| panic!("{section}.{key} is an integer"))
}

#[test]
fn the_expression_limits_match_the_contract() {
    let d = defaults();
    assert_eq!(int(&d, "expression_limits", "max_bytes"), MAX_BYTES as i64);
    assert_eq!(
        int(&d, "expression_limits", "max_ast_nodes"),
        MAX_NODES as i64
    );
    assert_eq!(int(&d, "expression_limits", "max_depth"), MAX_DEPTH as i64);
    assert_eq!(
        int(&d, "expression_limits", "max_nested_filters"),
        MAX_FILTERS as i64
    );
    assert_eq!(
        int(&d, "expression_limits", "max_scan_rows"),
        MAX_CELL_SCAN as i64
    );
}

#[test]
fn the_collaboration_backoff_matches_the_contract() {
    let d = defaults();
    assert_eq!(
        int(&d, "collaboration_backoff", "base_ms"),
        BACKOFF_BASE_MS as i64
    );
    assert_eq!(
        int(&d, "collaboration_backoff", "factor"),
        BACKOFF_FACTOR as i64
    );
    assert_eq!(
        int(&d, "collaboration_backoff", "cap_ms"),
        BACKOFF_CAP_MS as i64
    );
    assert_eq!(
        d["collaboration_backoff"]["jitter"].as_float(),
        Some(BACKOFF_JITTER)
    );
}

#[test]
fn the_predicate_defaults_match_the_contract() {
    let d = defaults();
    assert_eq!(d["predicates"]["cycle_policy"].as_str(), Some("warn"));
    assert_eq!(CyclePolicy::default(), CyclePolicy::Warn);

    let registry = PredicateRegistry::from_bytes(br#"{"part":{"transitive":true}}"#);
    let depth = registry.definitions["part"].max_depth.map(i64::from);
    assert_eq!(depth, Some(int(&d, "predicates", "transitive_max_depth")));

    let capped = PredicateRegistry::from_bytes(br#"{"part":{"transitive":true,"max_depth":99}}"#);
    assert!(capped.definitions.get("part").is_none_or(|p| {
        p.max_depth.map(i64::from) <= Some(int(&d, "predicates", "transitive_max_depth_cap"))
    }));
}

#[test]
fn the_sqlite_floor_matches_the_contract() {
    let d = defaults();
    assert_eq!(d["sqlite"]["minimum"].as_str(), Some("3.54.1"));
    assert!(rusqlite::version_number() >= 3_054_001);
}

#[test]
fn the_revision_record_and_matching_limits_match_the_contract() {
    let d = defaults();
    assert_eq!(
        int(&d, "catalog", "excerpt_chars"),
        crate::catalog::EXCERPT_CHARS as i64
    );
    assert_eq!(
        int(&d, "catalog", "records_per_note"),
        crate::catalog::RECORDS_PER_NOTE as i64
    );
    assert_eq!(
        int(&d, "catalog", "alignment_cells_max"),
        crate::matching::ALIGNMENT_CELLS_MAX as i64
    );
    assert_eq!(
        int(&d, "catalog", "short_line_chars"),
        crate::index::SHORT_LINE_CHARS as i64
    );
}

#[test]
fn the_scope_inheritance_depth_matches_the_contract() {
    let d = defaults();
    assert_eq!(
        int(&d, "block_ancestry", "max_depth"),
        i64::from(crate::metadata::SCOPE_MAX_DEPTH)
    );
}

#[test]
fn the_render_nesting_limit_matches_the_contract() {
    assert_eq!(
        int(&defaults(), "render", "max_nesting"),
        crate::markdown::MAX_RENDER_NESTING as i64
    );
}
