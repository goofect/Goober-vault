//! Pure helpers for the assertion keys the hardened index schema stores (REQ-ONT-22).
//!
//! Nothing here touches SQLite, files or threads. The index calls `assign_keys` (in
//! `index/qualifiers.rs`).

mod assertion_key;

pub use assertion_key::{AssertedRelation, AssertionKey, assign_keys};
