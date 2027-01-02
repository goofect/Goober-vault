//! notes-core: vault access, Markdown analysis, indexing, and change tracking.
//!
//! This crate has no dependency on Tauri or a window. Vault files remain the source of
//! truth; its SQLite index is rebuildable derived state stored outside the vault.

pub mod block_ops;
pub mod catalog;
pub mod collab;
pub mod concepts;
pub mod constructors;
pub mod context;
pub mod correspondences;
pub mod css;
#[cfg(test)]
mod defaults_contract;
pub mod derivations;
pub mod diagnostic;
pub mod drafts;
pub mod error;
pub mod fingerprint;
pub mod formula;
pub mod free_form;
pub mod graph;
pub mod identity;
pub mod index;
pub mod index_keys;
pub mod inference_rules;
pub mod keymap;
pub mod layouts;
mod link_source;
pub mod live;
mod lock;
pub mod looks;
pub mod mapping;
pub mod markdown;
mod matching;
pub mod metadata;
pub mod migrate;
pub mod note;
pub mod ops;
mod ordered_json;
mod platform;
pub mod predicates;
pub mod query;
pub mod rules;
pub mod search;
pub mod semantic_export;
pub mod session;
pub mod source_offset;
#[cfg(test)]
mod spec_schemas;
pub mod storage;
pub mod style_maker;
pub mod theme;
pub mod transfer;
pub mod value_type;
pub mod vault;
pub mod view_block;
pub mod views;
mod write_token;
mod yaml;

pub use block_ops::{
    BlockExtractPlan, BlockExtractPlanSummary, BlockMoveChangedNote, BlockMoveDestination,
    BlockMoveFinish, BlockMovePlan, BlockMovePlanSummary, BlockMovePosition, BlockMoveReferrer,
    BlockMoveReport, BlockMoveState, IncompleteBlockMove, SkippedBlockReferrer,
};
pub use catalog::SchemaResolution;
pub use error::{Error, Result};
pub use formula::{FormulaDiagnostic, FormulaResult, FormulaSeverity, FormulaValue};
pub use index::{
    Backlink, BlockAnchor, BlockRef, CitingNote, EmbedSlice, ExtractInheritedValue,
    ExtractLostPromotedEdge, HeadingAnchor, IndexedBlock, InferredEdgeRow, InferredEdges,
    LinkSuggestion, NoteAnchors, NoteBadge, NoteBlocks, NoteOverlay, OutgoingLink,
    OverlayAssertion, OverlayConcept, OverlayDirection, OverlayEntityRef, OverlayInferredEdge,
    OverlayLabel, OverlayQualifier, OverlayRedirect, OverlayTraceStep, PropertyKey, TagCount,
};
pub use index::{
    DEFAULT_TRAVERSE_DEPTH, ExportEdge, MAX_TRAVERSE_DEPTH, MAX_TRAVERSE_NODES, OntologyScheme,
    SkosFinding, Traversal, TraverseDirection, TraverseEdge, TraverseNode,
};
#[cfg(windows)]
pub use lock::windows_file_id;
pub use markdown::{
    Analysis, AnchorStatus, Block, Frontmatter, Link, LinkKind, PageOp, Rendered, SyntaxFacts, Tag,
    analyze, edit_pages, render_markdown, sanitize_html, syntax_facts,
};
pub use metadata::{
    PortableEdit, SchemaOutcome, SchemaSeverity, SchemaState, SchemaStatus, SchemaStatusDiagnostic,
};
pub use note::{NoteFile, NoteSource, RenderedNote, Revision, SaveOutcome};
pub use ops::{RenameReport, TrashEntry};
pub use query::{
    QueryDelta, QueryFilter, QueryOperator, QueryPage, QueryRequest, QueryRow, QueryScope,
    QuerySubscription,
};
pub use search::{Hit, HitKind};
pub use session::{
    ConceptCard, ConceptCheck, ConceptLabel, ConceptMapping, ConceptQuery, ConceptTerm, EventSink,
    ExistingConcept, LinkTarget, NewConcept, NoteFolders, NoteIdentityReview, NoteState,
    RelationDefinition, RelationDraft, RelationRename, RelationSchema, RelationSchemas, RenameLine,
    SchemaFile, SchemeOption, SessionStorage, TypeDraft, TypeField, TypeMatch, VaultEvent,
    VaultSession,
};
pub use source_offset::{LineTerminator, OffsetMapError, SourceEdit, SourceOffsetMap};
pub use vault::{
    Diagnostic, DiagnosticKind, EntryKind, TreeEntry, Vault, VaultInfo, content_evicted,
};
pub use write_token::replace_file;

/// Reads the validated, persisted identity from a vault's `.notes-app/vault.json`.
pub fn read_vault_identity(root: impl AsRef<std::path::Path>) -> Result<Option<String>> {
    identity::read_vault_id(root.as_ref())
}
