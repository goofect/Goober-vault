//! The index: a SQLite database OUTSIDE the vault, derived entirely from the vault's files
//! and safe to delete at any time. It never holds note bodies:
//!
//! - `note_fts` is a contentless FTS5 table (`content=''`, `contentless_delete=1`,
//!   `contentless_unindexed=1`) keyed by `file_id`. It stores the search terms only;
//!   snippets are cut from the file itself, read on demand. Its `tags` column holds the
//!   note's tags, front matter values and link targets.
//! - The only triggers keep `scopes` and the block-key rules (cycles, id collisions).
//!   Every change to a note is written by `write_note` inside the sync transaction,
//!   which deletes the note's old FTS row and inserts the new one.
//!
//! One writer: `Index` is owned by a single worker thread (see `session.rs`); everything
//! else reads through `IndexReader`, a separate read-only connection. WAL lets readers
//! run while the writer writes, but a read can still wait (for example on a checkpoint),
//! so both sides set a busy timeout, and a read that still times out returns the
//! retryable `index_busy` error rather than blocking the UI.
//!
//! Rebuild: when SQLite reports corruption/not-a-database, the schema version differs, or
//! `PRAGMA quick_check` fails, `Index::open` deletes the derived cache and starts again
//! (and says why). Busy, permission, and other operational errors are returned without
//! deleting the index. `Index::rebuild` clears every table in place and re-syncs from the
//! vault, so readers keep a valid connection throughout.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::Instant;

use std::time::Duration;

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;

use crate::catalog::{
    AppPropertyEntry, Before, BlockFingerprint, Catalog, EXCERPT_CHARS, Made, SeenNote,
    recorded_blocks,
};
use crate::formula::{
    Collection, FormulaCandidate, FormulaCollections, FormulaData, FormulaEngine, FormulaProgram,
    FormulaSeverity, FormulaValue,
};
use crate::markdown::{Analysis, AnchorStatus, LinkKind, analyze, link_name};
use crate::metadata::{
    DiagnosticSeverity, EffectiveProperty, ExtractedProperty, FieldSchema, Metadata,
    MetadataDiagnostic, PropertyOrigin, PropertyType, ResolvedSchema, SchemaRegistry,
    WorkspaceProblem, extract_properties, resolve_effective_properties,
};
use crate::note::{NoteFile, Revision};
use crate::query::{QueryFilter, QueryOperator, QueryPage, QueryRequest, QueryRow, QueryScope};
use crate::vault::{Diagnostic, DiagnosticKind, EntryKind, TreeEntry, Vault, is_note};
use crate::{Error, Result};

mod displaced;
mod effective_cache;
mod identity_evidence;
mod inferred;
mod note_write;
mod open_db;
mod overlay;
mod qualifier_rules;
mod qualifiers;
mod read_extract;
pub(crate) use read_extract::ExtractScopePreview;
pub use read_extract::{ExtractInheritedValue, ExtractLostPromotedEdge};
mod read_formulas;
mod read_inspector;
mod read_lookup;
mod read_mapping;
mod read_ontology_ops;
pub use read_ontology_ops::{
    DEFAULT_TRAVERSE_DEPTH, ExportEdge, MAX_TRAVERSE_DEPTH, MAX_TRAVERSE_NODES, OntologyScheme,
    SkosFinding, Traversal, TraverseDirection, TraverseEdge, TraverseNode,
};
mod read_overlay;
pub use read_overlay::{
    InferredEdgeRow, InferredEdges, NoteBadge, NoteOverlay, OverlayAssertion, OverlayConcept,
    OverlayDirection, OverlayEntityRef, OverlayInferredEdge, OverlayLabel, OverlayQualifier,
    OverlayRedirect, OverlayTraceStep,
};
mod read_views;
mod reader_open;
mod relation_cache;
mod relation_checks;
mod relation_rows;
mod sqlite_setup;
mod sync_pass;
mod typed_links;
mod view_rows;
#[allow(unused_imports)]
use displaced::*;
#[allow(unused_imports)]
use effective_cache::*;
use identity_evidence::*;
#[allow(unused_imports)]
use note_write::*;
pub use note_write::{frontmatter_aliases, frontmatter_tags};
#[allow(unused_imports)]
use open_db::*;
#[allow(unused_imports)]
use read_formulas::*;
#[allow(unused_imports)]
use read_inspector::*;
#[allow(unused_imports)]
use read_lookup::*;
#[allow(unused_imports)]
use read_views::*;
#[allow(unused_imports)]
use reader_open::*;
pub(crate) use relation_cache::local_today;
#[allow(unused_imports)]
use relation_cache::*;
use relation_checks::check_relations;
#[allow(unused_imports)]
use sqlite_setup::*;
pub use sqlite_setup::{
    current_schema_is_complete, current_schema_is_complete_for_rebuild, ensure_replaceable_index,
    ensure_supported_sqlite_version, inspect_storage_location,
};
#[allow(unused_imports)]
use sync_pass::*;
#[allow(unused_imports)]
use view_rows::*;

/// One indexed link that resolves to a note, without loading either note body.
#[derive(Debug, Clone, Serialize, TS)]
pub struct Backlink {
    /// The vault-relative path of the note containing this link.
    pub source_path: String,
    /// The source text's target, including any heading or block fragment.
    pub target: String,
    /// The 1-based source line containing the link.
    pub line: u32,
}

/// A note that cites a library work (REQ-LIB-09).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CitingNote {
    /// The vault-relative path of the citing note.
    pub source_path: String,
    pub article_id: String,
    /// The 1-based source line of the citation.
    pub line: u32,
}

/// One link written in a note, and the note it goes to.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct OutgoingLink {
    /// The link's target as written, including any heading or block fragment.
    pub target: String,
    /// The 1-based line containing the link.
    pub line: u32,
    /// The note it resolves to or, for a missing note, the path a new one would have.
    pub path: String,
    /// No file in the vault matches the link.
    pub missing: bool,
}

/// A tag and how many notes carry it (in the body or in front matter `tags`).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct TagCount {
    pub name: String,
    pub notes: u32,
}

/// A note offered while typing a link: matched by its name or one of its aliases.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LinkSuggestion {
    pub path: String,
    pub title: String,
    /// The alias that matched, when it was not the name.
    pub alias: Option<String>,
    /// The target name plus its own link-field keys, for a colliding alias. For a concept:
    /// its scheme's title, and its scope note when it has one.
    pub label: Option<String>,
    /// Set when this is a declared concept, not a note: the target to write inside `[[ ]]`,
    /// `scheme:id`. `path` is empty then, and `title` is the concept's
    /// preferred label.
    pub concept: Option<String>,
}

/// A heading a link can point at (`[[Note#Heading]]`).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct HeadingAnchor {
    pub text: String,
    /// The full path Obsidian accepts, e.g. "Intro#Details".
    pub path: String,
    pub line: u32,
}

/// An authored block ID a link can point at (`[[Note#^id]]`).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct BlockAnchor {
    pub id: String,
    pub kind: String,
    pub line: u32,
}

/// A revision-independent handle for a block. Authored anchors stay portable; generated
/// IDs are catalog identities (or deterministic provisional handles until first write).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockRef {
    pub note: String,
    pub block_id: String,
}

/// One block in a note listing. Source ranges stay inside the core.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct IndexedBlock {
    pub block: BlockRef,
    pub kind: String,
    pub line: u32,
    pub authored_anchor: Option<String>,
    pub heading_path: Option<String>,
    pub can_make_portable: bool,
    pub can_move: bool,
}

/// Blocks from one exact indexed note revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NoteBlocks {
    pub revision: Revision,
    pub blocks: Vec<IndexedBlock>,
}

/// Current identity and location hints for a requested embed slice. The editor uses the
/// authored anchor or heading path to re-resolve offsets from `LiveParse` after changes.
/// For unanchored canonical blocks, the ordinal resolves the initial live range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct EmbedSlice {
    pub block_id: Option<String>,
    /// The current indexed block ordinal, used to bind unanchored IDs to a LiveParse range.
    pub ordinal: Option<u32>,
    pub anchor: Option<String>,
    pub heading_path: Option<String>,
    pub line: Option<u32>,
    pub ambiguous: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexedBlockReferrer {
    pub note: String,
    pub revision: Revision,
}

/// What can follow `#` in a link to one note.
#[derive(Debug, Clone, Default, PartialEq, Serialize, TS)]
pub struct NoteAnchors {
    pub headings: Vec<HeadingAnchor>,
    pub blocks: Vec<BlockAnchor>,
}

/// A front matter key and how many notes use it.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct PropertyKey {
    pub key: String,
    pub notes: u32,
}

/// The schema the app creates its index from, which is `docs/contracts/schema.sql`, for the
/// release gate and contract tests that run outside this crate.
#[doc(hidden)]
pub fn live_index_schema() -> &'static str {
    sqlite_setup::SCHEMA
}

/// Bump when the schema changes, or what a note's text puts in it does; an index with another
/// version is rebuilt.
const SCHEMA_VERSION: i64 = 54;
/// A line this short that is in several places is not offered as moved
/// (`docs/contracts/defaults.toml`).
pub(crate) const SHORT_LINE_CHARS: usize = 20;
/// Notes read and parsed in parallel per step, so only this many bodies are in memory.
const CHUNK: usize = 16;
/// The longest text a list or table is narrowed by (REQ-VUE-33).
const MAX_VIEW_FILTER_CHARS: usize = 256;
const STATEMENT_CACHE_CAPACITY: usize = 128;
/// Stage 2's release benchmark selected 64 MiB (16,384 4 KiB pages) for the index writer;
/// measured by the index cache benchmark (D45).
const INDEX_CACHE_PAGES: i64 = 16_384;
/// How long either side waits on a lock before giving up with a retryable error.
const BUSY_TIMEOUT: Duration = Duration::from_millis(2000);
/// Keep a large WAL from lingering after an idle checkpoint.
const JOURNAL_SIZE_LIMIT_BYTES: i64 = 64 * 1024 * 1024;

/// Resolved location checks used by one-shot commands before opening app-owned stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageLocationStatus {
    pub path: PathBuf,
    pub inside_vault: bool,
    pub unresolved_symlink: bool,
    pub filesystem: crate::storage::FilesystemKind,
    pub sync_root: Option<(PathBuf, String)>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SyncReport {
    pub added: Vec<String>,
    /// Notes whose content changed since the index last saw them, with the new revision.
    pub changed: Vec<(String, Revision)>,
    pub removed: Vec<String>,
    /// Detected by content hash: a note that disappeared and one that appeared with the
    /// same bytes in the same sync. The index keeps its identity (files.file_id).
    pub renamed: Vec<(String, String)>,
    /// Notes that held text and now hold nothing (REQ-STO-15).
    pub emptied: Vec<String>,
    /// Durable block IDs that disappeared during this pass, with exact candidates only.
    pub identity_reviews: Vec<IdentityReview>,
    pub unchanged: u32,
    /// Notes read from disk to check their content hash.
    pub hashed: u32,
    /// Why the index was rebuilt from scratch, if it was.
    pub rebuilt: Option<String>,
    pub ms: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum IdentityMatch {
    AuthoredAnchor,
    ContentHash,
    /// A block of the same note that still shares words with the old one.
    SimilarText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct IdentityCandidate {
    pub block_id: String,
    pub path: String,
    pub matched_by: IdentityMatch,
    /// Where the candidate starts, and how it reads now.
    pub line: u32,
    pub excerpt: String,
    /// The candidate's text, which unlike a temporary handle outlasts other edits.
    #[serde(skip)]
    #[ts(skip)]
    pub(crate) content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct IdentityReview {
    pub block_id: String,
    pub from_path: String,
    pub anchor: Option<String>,
    pub fingerprint: BlockFingerprint,
    /// The start of the block as it last read.
    pub excerpt: Option<String>,
    pub candidates: Vec<IdentityCandidate>,
    /// True only when one exact anchor/content candidate exists elsewhere and the
    /// same evidence is gone from the source note.
    pub probable_move: bool,
}

#[derive(Debug, Clone)]
struct PreviousBlockIdentity {
    block_id: String,
    path: String,
    anchor: Option<String>,
    fingerprint: BlockFingerprint,
}

#[derive(Debug, Clone)]
struct CurrentBlockIdentity {
    block_id: String,
    path: String,
    anchor: Option<String>,
    fingerprint: BlockFingerprint,
    line: u32,
    excerpt: String,
}

impl SyncReport {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.changed.is_empty()
            && self.removed.is_empty()
            && self.renamed.is_empty()
    }
}

/// An integer a double cannot hold exactly. It is stored in `value_int` and not in `value_num`,
/// which would round it (REQ-PRP-11).
fn integer_beyond_double(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .filter(|value| value.unsigned_abs() > (1u64 << 53))
}

/// Reads a stored property number exactly: `COALESCE(value_num, value_int)` is REAL for
/// ordinary numbers and INTEGER for exact integers beyond 2^53.
fn get_number(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<serde_json::Number>> {
    use rusqlite::types::ValueRef;
    Ok(match row.get_ref(index)? {
        ValueRef::Integer(value) => Some(serde_json::Number::from(value)),
        ValueRef::Real(value) => serde_json::Number::from_f64(value),
        _ => None,
    })
}

struct Row {
    id: String,
    hash: String,
    size: i64,
    mtime_ms: Option<i64>,
}

#[derive(Debug, Clone)]
struct RelationDiagnostic {
    severity: Option<crate::metadata::DiagnosticSeverity>,
    key: String,
    block_id: Option<String>,
    code: String,
    message: String,
    span: Option<crate::metadata::ByteSpan>,
}

#[derive(Default)]
struct RelationMetrics {
    /// REQ-ONT-11 `in_degree_distinct`: distinct (predicate, source) pairs from other
    /// notes on stored edges.
    in_degree_distinct: HashMap<String, usize>,
    /// REQ-ONT-11 `in_edge_count`: stored incoming edge occurrences from other notes.
    /// An authored and a promoted row for the same (predicate, source, target) are one edge.
    in_edge_count: HashMap<String, usize>,
    declared_predicates: HashSet<String>,
    ancestors: HashMap<(String, String), Vec<String>>,
    ancestor_depths: HashMap<(String, String), Vec<(u8, String)>>,
    descendants: HashMap<(String, String), Vec<String>>,
    related: HashMap<(String, String), Vec<String>>,
    virtual_properties: HashMap<(String, String), Vec<String>>,
    /// What points at a note through a predicate nobody declared, under that same name.
    incoming_properties: HashMap<(String, String), Vec<String>>,
    diagnostics: HashMap<String, Vec<RelationDiagnostic>>,
    edges: Vec<crate::views::SavedViewEdge>,
    /// Linked notes already read, so rows sharing a neighbour read it once. `None` where
    /// the same pass writes what a later read would see.
    candidates: Option<std::cell::RefCell<HashMap<String, crate::formula::FormulaCandidate>>>,
}

#[derive(Debug, Clone)]
struct RelationEdge {
    predicate: String,
    source: String,
    target: Option<String>,
    target_text: String,
    origins: Vec<RelationOrigin>,
}

fn read_relation_edges(conn: &Connection, sql: &str) -> Result<Vec<RelationEdge>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, Option<u32>>(7)?,
            row.get::<_, Option<u32>>(8)?,
        ))
    })?;
    let mut edges = Vec::new();
    for row in rows {
        let (predicate, key, source, target, target_text, origin, block_id, start, end) = row?;
        let kind = match origin.as_str() {
            "authored" => RelationOriginKind::Authored,
            "promoted" => RelationOriginKind::Promoted,
            _ => {
                return Err(Error::Formula(format!(
                    "unknown relation origin '{origin}'"
                )));
            }
        };
        edges.push(RelationEdge {
            predicate,
            source: source.clone(),
            target,
            target_text,
            origins: vec![RelationOrigin {
                note: source,
                key,
                block_id,
                span: start
                    .zip(end)
                    .map(|(start, end)| crate::metadata::ByteSpan { start, end }),
                kind,
            }],
        });
    }
    Ok(edges)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RelationOrigin {
    note: String,
    key: String,
    block_id: Option<String>,
    span: Option<crate::metadata::ByteSpan>,
    kind: RelationOriginKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RelationOriginKind {
    Authored,
    Promoted,
}

#[derive(Default)]
struct QueryMetrics {
    backlinks: HashMap<String, usize>,
    relations: RelationMetrics,
}

/// Cycle and cost guards for one row's evaluation.
#[derive(Default)]
struct EvalGuard {
    /// `(entity, key)` pairs being resolved by `nearest` walks and candidate formulas.
    stack: HashSet<(String, String)>,
    /// Candidate formulas already evaluated, so shared targets are not walked again.
    formulas: HashMap<(String, String), CandidateFormula>,
    /// Candidate formulas nested inside one another.
    depth: usize,
}

/// A candidate's formula field: its value, and why it could not be computed.
type CandidateFormula = (
    Option<EffectiveProperty>,
    Option<crate::formula::FormulaDiagnostic>,
);

fn candidate_problem(code: &str, message: String) -> Option<crate::formula::FormulaDiagnostic> {
    Some(crate::formula::FormulaDiagnostic {
        code: code.into(),
        message,
        severity: FormulaSeverity::Warning,
    })
}

struct DerivationContext<'a> {
    registry: &'a crate::derivations::DerivationRegistry,
    request: &'a QueryRequest,
    metrics: &'a QueryMetrics,
    guard: &'a mut EvalGuard,
    exclude_shape_diagnostics: bool,
    known_properties: Option<&'a BTreeSet<String>>,
}

/// How much of the vault a sync re-reads.
#[derive(Debug, Clone, Copy)]
pub enum SyncScope<'a> {
    /// Hash every note, even those whose size and modification time look unchanged
    /// (external tools can preserve both). Used on open, after missed events, on request.
    Full,
    /// Hash only notes that are new, whose size or modification time changed, or that are
    /// named here (paths the watcher or the app reported). Used for passes after events.
    Changed(&'a std::collections::HashSet<String>),
}

pub struct Index {
    conn: Connection,
    path: PathBuf,
    /// Held only in memory (a shared-cache URI in `path`), for a read-only vault (D66).
    memory: bool,
    /// Device-local vocabulary packs (`<app-data>/vocab/`), read at each sync when set.
    vocab_dir: Option<PathBuf>,
}

enum OpenFailure {
    Rebuild(String),
    Fatal(rusqlite::Error),
}

/// Writes everything the index knows about one note, replacing what was there.
#[derive(Clone, Copy)]
struct NoteWriteOptions<'a> {
    block_ids: &'a [String],
    app_properties: &'a HashMap<String, Vec<AppPropertyEntry>>,
    schemas: &'a SchemaRegistry,
    task_statuses: &'a crate::metadata::TaskStatusMap,
    lossy: bool,
    /// Each block's fingerprint; empty without a catalog.
    fingerprints: &'a [crate::catalog::BlockFingerprint],
    /// Catalog note ids by vault-relative path; paths missing here get a session-only id.
    catalog_file_ids: &'a HashMap<String, String>,
}

/// A sync or rebuild written in an open transaction, not yet visible to readers.
pub struct PendingSync<'a> {
    tx: Transaction<'a>,
    pub report: SyncReport,
    started: Instant,
    _sync_lock: Option<fs::File>,
    catalog: Option<&'a Catalog>,
    unbound_identities: Vec<(String, BlockFingerprint)>,
    /// Notes this index held that are no longer on disk.
    vanished_notes: Vec<String>,
    /// Texts read with their stored IDs, to be recorded.
    seen_notes: Vec<SeenNote>,
}

/// Read-only queries. Paths in, facts out; the frontend never sends SQL.
#[doc(hidden)]
pub struct OwnedConnection(Connection);

struct BorrowedConnection<'a>(&'a Connection);

/// The fields each block's own schemas declare, by block ID.
type BlockFields =
    HashMap<String, std::collections::BTreeMap<String, crate::metadata::FieldSchema>>;

/// The stored JSON of each property, by block, lowercase key and origin.
type PropertyJson = HashMap<(Option<String>, String, String), Option<String>>;

struct IndexedPropertyData {
    blocks: BlockFields,
    parents: HashMap<String, Option<String>>,
    properties: Vec<ExtractedProperty>,
    schema: ResolvedSchema,
    property_json: PropertyJson,
}

pub struct IndexReader<C = OwnedConnection> {
    conn: C,
}

#[cfg(test)]
struct TestQueryProgressState {
    started: std::sync::mpsc::SyncSender<()>,
    calls: usize,
}

#[cfg(test)]
pub(crate) struct TestQueryProgressHook {
    database: *mut rusqlite::ffi::sqlite3,
    _state: Box<TestQueryProgressState>,
}

#[cfg(test)]
unsafe extern "C" fn test_query_progress(user_data: *mut std::ffi::c_void) -> std::ffi::c_int {
    let state = unsafe { &mut *user_data.cast::<TestQueryProgressState>() };
    state.calls += 1;
    if state.calls == 1_000 {
        // Skip progress callbacks from statement preparation and signal active VM work.
        let _ = state.started.try_send(());
    }
    0
}

#[cfg(test)]
impl Drop for TestQueryProgressHook {
    fn drop(&mut self) {
        unsafe {
            rusqlite::ffi::sqlite3_progress_handler(self.database, 0, None, std::ptr::null_mut());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockLocation {
    pub path: String,
    pub ordinal: u32,
    pub anchor: Option<String>,
    pub revision_hash: String,
}

impl<C> IndexReader<C> where C: Deref<Target = Connection> {}

#[cfg(test)]
mod concept_completion_tests;
#[cfg(test)]
mod graph_inferred_tests;
#[cfg(test)]
mod ontology_ops_tests;
#[cfg(test)]
mod relation_shape_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod typed_link_tests;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ValidationReport {
    pub diagnostics: Vec<WorkspaceProblem>,
}

/// Validates the vault with the same parser, schema, predicate, and catalog paths used by
/// the app. All index work is transient and the catalog is opened read-only.
pub fn validate_vault(vault: &Vault) -> Result<ValidationReport> {
    fn serialized_code<T: Serialize>(value: T) -> String {
        serde_json::to_value(value)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| "validation".into())
    }

    fn diagnostic_problem(diagnostic: Diagnostic) -> WorkspaceProblem {
        WorkspaceProblem {
            path: diagnostic.path,
            code: serialized_code(diagnostic.kind),
            message: diagnostic.message,
            severity: Some(DiagnosticSeverity::Warning),
            key: None,
        }
    }

    let catalog = Catalog::open_read_only(vault.root())?;
    let mut index = Index::open_in_memory()?;
    index.sync_with_catalog(vault, &catalog)?;
    let reader = index.reader()?;
    let duplicate_schema_ids = catalog.observe_schema_versions()?;
    let mut diagnostics = vault
        .diagnostics()
        .into_iter()
        .map(diagnostic_problem)
        .chain(reader.diagnostics()?.into_iter().map(diagnostic_problem))
        .collect::<Vec<_>>();
    diagnostics.extend(reader.workspace_metadata_problems()?);

    for diagnostic in SchemaRegistry::load(vault.root())?.diagnostics {
        diagnostics.push(WorkspaceProblem {
            path: ".notes-app/schemas".into(),
            code: diagnostic.code.clone(),
            message: diagnostic.message,
            severity: Some(if diagnostic.code.ends_with("_info") {
                DiagnosticSeverity::Info
            } else {
                DiagnosticSeverity::Warning
            }),
            key: diagnostic.key,
        });
    }
    for schema_id in duplicate_schema_ids {
        diagnostics.push(WorkspaceProblem {
            path: ".notes-app/schemas".into(),
            code: "duplicate_schema_id".into(),
            message: format!("More than one schema file declares '{schema_id}'."),
            severity: Some(DiagnosticSeverity::Error),
            key: Some(schema_id),
        });
    }

    let predicates = crate::predicates::PredicateRegistry::load(vault.root())
        .map_err(|error| Error::Catalog(error.to_string()))?;
    for diagnostic in predicates.diagnostics {
        diagnostics.push(WorkspaceProblem {
            path: ".notes-app/predicates.json".into(),
            code: diagnostic.code.clone(),
            message: diagnostic.message,
            severity: Some(if diagnostic.code.ends_with("_info") {
                DiagnosticSeverity::Info
            } else {
                DiagnosticSeverity::Warning
            }),
            key: diagnostic.predicate,
        });
    }

    let concepts = crate::concepts::ConceptRegistry::load(vault.root());
    for problem in
        crate::correspondences::Correspondences::load(vault.root()).problems_with(&concepts)
    {
        diagnostics.push(WorkspaceProblem {
            path: problem.path,
            code: problem.code.into(),
            message: problem.message,
            severity: Some(DiagnosticSeverity::Warning),
            key: None,
        });
    }

    for (path, problems) in reader.relation_metrics(vault)?.diagnostics {
        diagnostics.extend(problems.into_iter().map(|diagnostic| WorkspaceProblem {
            path: path.clone(),
            code: diagnostic.code,
            message: diagnostic.message,
            severity: Some(DiagnosticSeverity::Warning),
            key: Some(diagnostic.key),
        }));
    }

    diagnostics.sort_by(|a, b| {
        (
            &a.path,
            &a.code,
            &a.key,
            &a.message,
            a.severity.map(serialized_code),
        )
            .cmp(&(
                &b.path,
                &b.code,
                &b.key,
                &b.message,
                b.severity.map(serialized_code),
            ))
    });
    diagnostics.dedup();
    Ok(ValidationReport { diagnostics })
}
