//! Typed, index-backed query requests and live-query result shapes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::formula::FormulaResult;
use crate::metadata::EffectiveProperty;
use crate::rules::RuleEvaluation;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum QueryScope {
    Notes,
    Blocks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum QueryOperator {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Contains,
    IsNull,
    IsNotNull,
}

/// A value-only filter evaluated against indexed effective properties. Raw SQL and
/// formula text are never accepted as filter inputs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct QueryFilter {
    pub property: String,
    pub operator: QueryOperator,
    #[ts(type = "unknown | null")]
    pub value: Option<Value>,
}

/// A page of notes or blocks. Formula IDs are schema property keys, never expressions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct QueryRequest {
    pub scope: QueryScope,
    pub filters: Vec<QueryFilter>,
    pub formula_ids: Vec<String>,
    pub cursor: Option<String>,
    pub page_size: u32,
    /// The machine's local date for `today()`, formatted `YYYY-MM-DD`.
    pub today: String,
    /// Limits the page to one note's own entry or blocks, by vault-relative path. A note
    /// pane uses block subscriptions to follow every block's rule attributes (W3.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct QueryRow {
    /// Stable within a scope: a note path for notes, the catalog block ID for blocks.
    pub entity_id: String,
    pub note: String,
    /// Filesystem modified time in UTC milliseconds, or `None` when stat failed.
    #[ts(type = "number | null")]
    pub modified: Option<i64>,
    pub block_id: Option<String>,
    pub kind: Option<String>,
    pub properties: Vec<EffectiveProperty>,
    pub formulas: BTreeMap<String, FormulaResult>,
    /// Attributes from visual rules in `.notes-app/rules` (W3.2), recomputed with the row,
    /// so a live query's row delta carries attribute changes too. Absent when the vault
    /// declares no visual rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rules: Option<RuleEvaluation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct QueryPage {
    pub rows: Vec<QueryRow>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct QuerySubscription {
    pub subscription_id: String,
    pub initial: QueryPage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct QueryDelta {
    pub subscription_id: String,
    pub added: Vec<QueryRow>,
    pub changed: Vec<QueryRow>,
    pub removed: Vec<String>,
    /// Current rows whose formulas are temporarily null while the index refreshes.
    pub refreshing: Vec<QueryRow>,
    /// Rows whose refresh completed, including passes that did not change their result.
    pub refreshed: Vec<String>,
}
