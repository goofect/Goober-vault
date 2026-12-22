//! Pure helpers for the keys and values the hardened index schema stores (REQ-ONT-22).
//!
//! Nothing here touches SQLite, files or threads, so the live index, the catalog and the tests
//! can share them. The index calls only `assign_keys` (in `index/qualifiers.rs`). The
//! canonical JSON, ID check, number column and temporal helpers have no caller outside this
//! module.

mod assertion_key;
mod canonical_json;
mod ids;
mod numeric;
mod temporal;

pub use assertion_key::{AssertedRelation, AssertionKey, assign_keys};
pub use canonical_json::{canonicalize, canonicalize_str};
pub use ids::{ensure_scope_id_safe, is_scope_id_safe};
pub use numeric::{NumberColumns, number_columns, parse_number_columns};
pub use temporal::{TemporalKind, to_epoch_millis};
