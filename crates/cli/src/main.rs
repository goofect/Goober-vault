//! notes: the core without a window. Patches use the core's revision-checked save path.

mod naming;
mod reference;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use notes_core::catalog::{Catalog, EventLayout};
use notes_core::context::{self, ContextRequest};
use notes_core::free_form;
use notes_core::index::{Index, IndexReader};
use notes_core::metadata::{DiagnosticSeverity, PropertyPatch, PropertyTarget, WorkspaceProblem};
use notes_core::migrate;
use notes_core::query::{QueryPage, QueryRequest, QueryScope};
use notes_core::session::PropertyPatchOutcome;
use notes_core::storage::{FilesystemKind, SyncSettings};
use notes_core::transfer::{
    BackupOptions, DraftSource, backup_workspace_with_drafts, export_obsidian, import_vault,
};
use notes_core::views::{
    SavedViewKind, SavedViewRequest, SavedViewResult, SavedViewSelector, SavedViewSource,
    SavedViewSpec,
};
use notes_core::{EntryKind, Revision, SaveOutcome, Vault, VaultSession, search::search};

#[derive(Parser)]
#[command(name = "notes", version, about = "Tools over a vault folder")]
struct Cli {
    /// Print one stable JSON value for the selected command.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate the vault through the core's parser, schemas, predicates, and catalog.
    Validate {
        vault: PathBuf,
        /// Exit with code 1 when validation diagnostics are present.
        #[arg(long)]
        strict: bool,
    },
    /// Print the vault's tree in display order.
    Tree { vault: PathBuf },
    /// Search names and note text.
    Search {
        vault: PathBuf,
        query: String,
        /// Existing per-user index file. This command never creates or updates an index.
        #[arg(long)]
        index: PathBuf,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Run a saved view, a typed view expression, or a JSON QueryRequest against an existing index.
    #[command(group(
        clap::ArgGroup::new("query_source")
            .required(true)
            .args(["view_id", "expr", "request_file"])
    ))]
    Query {
        vault: PathBuf,
        /// Saved view ID from `.notes-app/views/`.
        view_id: Option<String>,
        /// Existing per-user index file. This command never creates or updates an index.
        #[arg(long)]
        index: PathBuf,
        /// A typed view expression, the same language as a saved view's `where`.
        #[arg(long)]
        expr: Option<String>,
        /// Rows an expression matches: notes (the default) or blocks.
        #[arg(long, value_enum, conflicts_with_all = ["view_id", "request_file"])]
        scope: Option<ScopeArg>,
        /// Path to a JSON QueryRequest file.
        #[arg(long = "request-file")]
        request_file: Option<PathBuf>,
        /// Focused note, by vault-relative path, for a view whose source is `focus`.
        #[arg(long, conflicts_with = "request_file")]
        focus: Option<String>,
        /// Continue after this cursor from a previous page.
        #[arg(long, conflicts_with = "request_file")]
        cursor: Option<String>,
        /// Rows per page, 1 to 1,000.
        #[arg(long, default_value_t = 100, conflicts_with = "request_file")]
        page_size: u32,
        /// Local date for `today()`, as YYYY-MM-DD. Defaults to this machine's date.
        #[arg(long, conflicts_with = "request_file")]
        today: Option<String>,
    },
    /// Patch a Markdown property or task using the core's revision-checked path.
    Patch {
        vault: PathBuf,
        /// Path relative to the vault, e.g. "Group/Entry.md".
        note: String,
        /// Per-user data folder shared with the desktop app; it must be outside the vault.
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
        /// "file" for frontmatter, or a stable block ID.
        #[arg(long)]
        scope: String,
        /// Property key; omitted only for --toggle-task.
        #[arg(
            long,
            required_unless_present = "toggle_task",
            conflicts_with = "toggle_task"
        )]
        key: Option<String>,
        /// Set a property value (the default patch kind).
        #[arg(long, required_unless_present_any = ["remove", "toggle_task"], conflicts_with_all = ["remove", "toggle_task"])]
        value: Option<String>,
        /// Remove the property named by --key.
        #[arg(long, conflicts_with_all = ["toggle_task", "value", "replace"])]
        remove: bool,
        /// Toggle the task identified by --scope.
        #[arg(long = "toggle-task", conflicts_with_all = ["remove", "key", "value", "replace"])]
        toggle_task: bool,
        /// Expected BLAKE3 revision hash of the note.
        #[arg(long)]
        rev: String,
        /// Prior value confirmed for replacing a cardinality-one predicate.
        #[arg(long, conflicts_with_all = ["remove", "toggle_task"])]
        replace: Option<String>,
    },
    /// Plan or apply a declared, revision-checked vault migration.
    Migrate {
        vault: PathBuf,
        migration_id: String,
        /// Per-user data folder shared with the desktop app; it must be outside the vault.
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
        /// Apply the planned migration. Without this flag the command is a dry run.
        #[arg(long)]
        apply: bool,
    },
    /// Compile a declared, read-only context packet for one note.
    Context {
        vault: PathBuf,
        context_id: String,
        /// Path relative to the vault.
        note_path: String,
        /// Existing per-user index file. This command never creates or updates an index.
        #[arg(long)]
        index: PathBuf,
    },
    /// Export the note graph as csv-edges, Turtle or JSON-LD (optional, lossy). Reads an
    /// existing index and never creates, updates or fetches anything.
    GraphExport {
        vault: PathBuf,
        /// Existing per-user index file.
        #[arg(long)]
        index: PathBuf,
        /// `csv-edges`, `turtle-1.1` (alias `rdf-1.1`), `json-ld-1.1`, or `trig-1.1`
        /// (RDF 1.1 with note IDs, qualifiers, graphs and `.notes-app/mapping.json`).
        #[arg(long)]
        format: String,
        /// Also export edges the declared rules infer.
        #[arg(long)]
        include_inferred: bool,
        /// Prefix of the generated IRIs. Defaults to `urn:notes:`.
        #[arg(long)]
        base: Option<String>,
        /// A locally cached JSON-LD `@context` file to embed. URLs are refused.
        #[arg(long)]
        context_file: Option<PathBuf>,
        /// Run an optional lint over the declared concepts: `skos`. Findings go to stderr
        /// as `lint<TAB>code<TAB>severity<TAB>message` and never change the exit code.
        #[arg(long)]
        lint: Option<String>,
    },
    /// List types, properties and relations with no RDF term, and what `trig-1.1` leaves
    /// out. Reads an existing index.
    MappingCoverage {
        vault: PathBuf,
        /// Existing per-user index file.
        #[arg(long)]
        index: PathBuf,
    },
    /// Print a note's ID, which carries the relations it states, and its URI. Takes a
    /// note path or an ID copied earlier, and reads an existing index.
    NoteId {
        vault: PathBuf,
        /// Path relative to the vault, or a note ID.
        note: String,
        /// Existing per-user index file.
        #[arg(long)]
        index: PathBuf,
        /// Prefix of the generated IRIs. Defaults to the mapping file's, else `urn:notes:`.
        #[arg(long)]
        base: Option<String>,
    },
    /// Render one note to sanitised HTML.
    Render {
        vault: PathBuf,
        /// Path relative to the vault, e.g. "Group/Entry.md".
        note: String,
    },
    /// Rebuild or inspect the derived SQLite index.
    Index {
        #[command(subcommand)]
        command: IndexCommand,
    },
    /// Import, export, or back up workspace files through the core transfer paths.
    Transfer {
        #[command(subcommand)]
        command: TransferCommand,
    },
    /// Inspect or checkpoint the synced catalog.
    Catalog {
        #[command(subcommand)]
        command: CatalogCommand,
    },
    /// Inspect, check, or switch the vault's free-form CSS for this device.
    Css {
        #[command(subcommand)]
        command: CssCommand,
    },
    /// Search and suggest articles from the Encyclopedia Library (W8).
    Ref {
        #[command(subcommand)]
        command: reference::RefCommand,
    },
    /// Check SQLite storage locations, sync roots, and note encodings.
    Doctor {
        vault: PathBuf,
        /// Existing or future per-user SQLite index path; the draft path is its sibling.
        #[arg(long)]
        index: PathBuf,
        /// Folder containing the device-local sync.json file.
        #[arg(long, required = true)]
        settings_dir: PathBuf,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum ScopeArg {
    Notes,
    Blocks,
}

impl From<ScopeArg> for QueryScope {
    fn from(scope: ScopeArg) -> Self {
        match scope {
            ScopeArg::Notes => QueryScope::Notes,
            ScopeArg::Blocks => QueryScope::Blocks,
        }
    }
}

#[derive(Subcommand)]
enum CssCommand {
    /// Say whether the CSS is on for this device, how big the file is, and what it reports.
    Status {
        vault: PathBuf,
        /// Per-user data folder shared with the desktop app.
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
    },
    /// Turn the CSS on for this device.
    Enable {
        vault: PathBuf,
        /// Per-user data folder shared with the desktop app.
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
    },
    /// Turn the CSS off for this device. Works when the app cannot be used.
    Disable {
        vault: PathBuf,
        /// Per-user data folder shared with the desktop app.
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
    },
    /// Check the file without the line height check, which needs the app. Exits with code
    /// 1 when something was dropped.
    Check { vault: PathBuf },
}

#[derive(Subcommand)]
enum IndexCommand {
    /// Rebuild the index in one core transaction.
    Rebuild {
        vault: PathBuf,
        #[arg(long)]
        index: PathBuf,
        /// Folder containing the device-local sync.json file.
        #[arg(long, required = true)]
        settings_dir: PathBuf,
    },
    /// Inspect an index without creating or updating it.
    Status {
        vault: PathBuf,
        #[arg(long)]
        index: PathBuf,
        /// Folder containing the device-local sync.json file.
        #[arg(long, required = true)]
        settings_dir: PathBuf,
    },
}

#[derive(Subcommand)]
enum TransferCommand {
    /// Copy a source vault into an existing destination without overwriting.
    Import {
        source: PathBuf,
        destination: PathBuf,
    },
    /// Export Markdown notes and authored anchors only.
    Export {
        vault: PathBuf,
        destination: PathBuf,
    },
    /// Create and verify a workspace backup in a new destination folder.
    Backup {
        vault: PathBuf,
        destination: PathBuf,
        /// Leave schemas, predicates, and task statuses out of the backup.
        #[arg(long)]
        exclude_data_model: bool,
        /// Leave the synced catalog out of the backup.
        #[arg(long)]
        exclude_catalog: bool,
        /// Leave themes and rules out of the backup.
        #[arg(long)]
        exclude_themes_and_rules: bool,
        /// Leave saved views out of the backup.
        #[arg(long)]
        exclude_views: bool,
        /// Leave layouts and the keymap out of the backup.
        #[arg(long)]
        exclude_layouts_and_keymap: bool,
        /// Leave migrations and contexts out of the backup.
        #[arg(long)]
        exclude_migrations_and_contexts: bool,
        /// Leave Yrs logs out of the backup.
        #[arg(long)]
        exclude_yrs_logs: bool,
        /// Path to this vault's device-local draft SQLite file; opts into including a snapshot.
        #[arg(long, value_name = "SQLITE", requires = "vault_id")]
        drafts: Option<PathBuf>,
        /// Vault ID from `.notes-app/vault.json`; required with --drafts.
        #[arg(long, value_name = "ID", requires = "drafts")]
        vault_id: Option<String>,
    },
}

#[derive(Subcommand)]
enum CatalogCommand {
    /// Create a durable catalog checkpoint.
    Checkpoint {
        vault: PathBuf,
        #[arg(long)]
        index: PathBuf,
        /// Folder containing the device-local sync.json file.
        #[arg(long, required = true)]
        settings_dir: PathBuf,
    },
    /// List unresolved catalog and synchronization conflicts.
    Conflicts { vault: PathBuf },
    /// List catalog devices in device-ID order.
    Devices { vault: PathBuf },
}

fn open(path: &std::path::Path) -> Result<Vault, String> {
    let v = Vault::open(path).map_err(|e| e.to_string())?;
    let i = v.info();
    eprintln!(
        "opened vault: {} notes, {} attachments, {} folders, {:.1} MB of notes",
        i.note_count,
        i.attachment_count,
        i.folder_count,
        i.note_bytes as f64 / 1e6
    );
    Ok(v)
}

fn open_index(vault: &Vault, path: &std::path::Path) -> Result<IndexReader, String> {
    let path = path
        .canonicalize()
        .map_err(|_| "the existing index file is unavailable".to_string())?;
    if path.starts_with(vault.root()) {
        return Err("the index must be outside the vault".into());
    }
    IndexReader::open(&path).map_err(|e| e.to_string())
}

fn run_css(command: CssCommand, json: bool) -> Result<(), CliError> {
    let text = |error: notes_core::Error| error.to_string();
    let (vault, data_dir, switch) = match command {
        CssCommand::Check { vault } => {
            // A device's own theme choice is not read here: the vault's bound theme is.
            let theme = free_form::chosen_theme(&vault, None);
            let problems = free_form::check(&vault, theme.as_deref())
                .map_err(text)?
                .problems;
            if problems.is_empty() || !json {
                print_validation_report(&problems, json)?;
            }
            return match problems.len() {
                0 => Ok(()),
                count => Err(CliError::WithOutput {
                    message: format!("{count} problems in the vault's stylesheets"),
                    output: serde_json::json!({ "diagnostics": problems }),
                    exit_code: 1,
                }),
            };
        }
        CssCommand::Status { vault, data_dir } => (vault, data_dir, None),
        CssCommand::Enable { vault, data_dir } => (vault, data_dir, Some(true)),
        CssCommand::Disable { vault, data_dir } => (vault, data_dir, Some(false)),
    };
    let store = free_form::store_dir(&data_dir, &vault).map_err(text)?;
    if let Some(enabled) = switch {
        // A wrong folder would report success and change nothing in the app.
        if !store.is_dir() {
            return Err(CliError::Failure(
                "the app has no data for this vault in that data folder".into(),
            ));
        }
        free_form::write_switch(&store, enabled).map_err(text)?;
        if json {
            emit_json(serde_json::json!({ "enabled": enabled }))?;
        } else {
            println!("enabled\t{enabled}");
        }
        return Ok(());
    }
    let theme = free_form::chosen_theme(&vault, None);
    let mut loaded = free_form::load(&vault, Some(&store), theme.as_deref()).map_err(text)?;
    if !loaded.load.enabled {
        // The file is still worth describing while it is off.
        let file = free_form::check(&vault, theme.as_deref()).map_err(text)?;
        loaded.size = file.size;
        loaded.problems.extend(file.problems);
    }
    if json {
        emit_json(serde_json::json!({
            "enabled": loaded.load.enabled,
            "size": loaded.size,
            "diagnostics": loaded.problems,
        }))?;
    } else {
        println!("enabled\t{}", loaded.load.enabled);
        println!(
            "size\t{}",
            loaded.size.map_or("-".into(), |size| size.to_string())
        );
        print_validation_report(&loaded.problems, false)?;
    }
    Ok(())
}

fn emit_json(value: serde_json::Value) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string(&value).map_err(|error| error.to_string())?
    );
    Ok(())
}

fn print_query_page(page: &QueryPage, json: bool) -> Result<(), String> {
    if json {
        return emit_json(serde_json::to_value(page).map_err(|e| e.to_string())?);
    }

    println!("NOTE\tPROPERTIES\tFORMULAS");
    for row in &page.rows {
        let note = row
            .block_id
            .as_deref()
            .map(|block_id| format!("{}#^{block_id}", row.note))
            .unwrap_or_else(|| row.note.clone());
        let properties = row
            .properties
            .iter()
            .map(|property| {
                let value = property
                    .value
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .unwrap_or_else(|| "null".into());
                Ok(format!("{}={value}", property.key))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let formulas = row
            .formulas
            .iter()
            .map(|(key, value)| {
                serde_json::to_string(value)
                    .map(|value| format!("{key}={value}"))
                    .map_err(|e| e.to_string())
            })
            .collect::<Result<Vec<_>, String>>()?;
        println!(
            "{note}\t{}\t{}",
            if properties.is_empty() {
                "-".into()
            } else {
                properties.join(", ")
            },
            if formulas.is_empty() {
                "-".into()
            } else {
                formulas.join(", ")
            }
        );
    }
    if let Some(cursor) = &page.next_cursor {
        println!("next_cursor\t{cursor}");
    }
    Ok(())
}

/// The ID the core sees for an `--expr` query. It never names a file on disk: the view is
/// handed to the core in memory, so a saved view with this ID is not read.
const EXPRESSION_VIEW_ID: &str = "expr";

/// Builds the same typed request the desktop app sends to run a saved view. An expression
/// becomes an in-memory list view whose source is that `where`; the core compiles it.
fn view_request(
    view_id: Option<String>,
    expression: Option<String>,
    scope: QueryScope,
    focused_note: Option<String>,
    cursor: Option<String>,
    page_size: u32,
    today: Option<String>,
) -> Result<SavedViewRequest, String> {
    let today = match today {
        Some(today) => {
            chrono::NaiveDate::parse_from_str(&today, "%Y-%m-%d")
                .map_err(|_| "--today must be a date written YYYY-MM-DD".to_string())?;
            today
        }
        None => chrono::Local::now().date_naive().to_string(),
    };
    let (id, view) = match (view_id, expression) {
        (Some(id), None) => (id, None),
        (None, Some(expression)) => (
            EXPRESSION_VIEW_ID.to_string(),
            Some(SavedViewSpec {
                id: EXPRESSION_VIEW_ID.into(),
                name: "Expression".into(),
                kind: SavedViewKind::List,
                source: SavedViewSource::Selector(SavedViewSelector {
                    scope: Some(scope),
                    schema: None,
                    folder: None,
                    tag: None,
                    links_to: None,
                    links_from: None,
                    expression: Some(expression),
                }),
                fields: Vec::new(),
                sort: Vec::new(),
                group_by: None,
                column_field: None,
                tree: None,
                edge_predicates: Vec::new(),
                rules: Vec::new(),
                on_drop: None,
                on_connect: None,
                lens: None,
                canvas: Default::default(),
            }),
        ),
        _ => return Err("give either a saved view ID or --expr".into()),
    };
    Ok(SavedViewRequest {
        id,
        focused_note,
        cursor,
        page_size,
        today,
        view,
        overrides: None,
    })
}

fn print_view_result(result: &SavedViewResult, json: bool) -> Result<(), String> {
    if json {
        return emit_json(serde_json::to_value(result).map_err(|e| e.to_string())?);
    }
    print_query_page(&result.page, false)?;
    if let Some(total) = result.total {
        println!("total\t{total}");
    }
    for group in &result.groups {
        let value = serde_json::to_string(&group.value).map_err(|e| e.to_string())?;
        println!("group\t{value}\t{}", group.entity_ids.len());
    }
    for edge in &result.edges {
        println!(
            "edge\t{}\t{}\t{}",
            quote(&edge.predicate)?,
            quote(&edge.source)?,
            quote(&edge.target)?
        );
    }
    Ok(())
}

fn print_validation_report(diagnostics: &[WorkspaceProblem], json: bool) -> Result<(), String> {
    if json {
        return emit_json(serde_json::json!({"diagnostics": diagnostics}));
    }

    println!("PATH\tSEVERITY\tCODE\tKEY\tMESSAGE");
    for diagnostic in diagnostics {
        let severity = match diagnostic.severity {
            Some(DiagnosticSeverity::Error) => "error",
            Some(DiagnosticSeverity::Warning) | None => "warning",
            Some(DiagnosticSeverity::Info) => "info",
        };
        let path = serde_json::to_string(&diagnostic.path).map_err(|e| e.to_string())?;
        let key = diagnostic
            .key
            .as_deref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or_else(|| "-".into());
        let message = serde_json::to_string(&diagnostic.message).map_err(|e| e.to_string())?;
        println!("{path}\t{severity}\t{}\t{key}\t{message}", diagnostic.code);
    }
    Ok(())
}

enum CliError {
    Failure(String),
    Conflict(String),
    WithOutput {
        message: String,
        output: serde_json::Value,
        exit_code: u8,
    },
}

impl From<String> for CliError {
    fn from(message: String) -> Self {
        Self::Failure(message)
    }
}

impl From<&str> for CliError {
    fn from(message: &str) -> Self {
        Self::Failure(message.to_string())
    }
}

struct PatchOptions {
    vault: PathBuf,
    note: String,
    data_dir: PathBuf,
    scope: String,
    key: Option<String>,
    value: Option<String>,
    remove: bool,
    toggle_task: bool,
    expected_revision: String,
    replace: Option<String>,
}

fn report_save_outcome(
    outcome: SaveOutcome,
    expected_revision: &str,
    json: bool,
) -> Result<(), CliError> {
    match outcome {
        SaveOutcome::Saved { revision } => {
            if json {
                emit_json(serde_json::json!({"revision": revision.hash}))?;
            } else {
                println!("revision\t{}", revision.hash);
            }
        }
        SaveOutcome::Conflict { disk } => {
            return Err(CliError::Conflict(format!(
                "patch conflict: expected {expected_revision}, current {}",
                disk.hash
            )));
        }
    }
    Ok(())
}

fn open_patch_session<T>(
    note: &str,
    mut check_draft: impl FnMut() -> Result<bool, String>,
    open_session: impl FnOnce() -> Result<T, String>,
) -> Result<T, CliError> {
    if check_draft().map_err(CliError::Failure)? {
        return Err(format!("note_has_unsaved_draft: {note} has an unsaved draft").into());
    }
    let session = open_session().map_err(CliError::Failure)?;
    if check_draft().map_err(CliError::Failure)? {
        return Err(format!("note_has_unsaved_draft: {note} has an unsaved draft").into());
    }
    Ok(session)
}

fn patch_note(options: PatchOptions, json: bool) -> Result<(), CliError> {
    let PatchOptions {
        vault,
        note,
        data_dir,
        scope,
        key,
        value,
        remove,
        toggle_task,
        expected_revision,
        replace,
    } = options;
    if expected_revision.len() != 64
        || !expected_revision
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("--rev must be a 64-character BLAKE3 hash".into());
    }
    let expected_revision = expected_revision.to_ascii_lowercase();
    let base = Revision {
        size: 0,
        mtime_ms: None,
        hash: expected_revision.clone(),
    };
    if toggle_task && (scope.is_empty() || scope == "file") {
        return Err("--toggle-task requires --scope <task-block-id>".into());
    }
    let target = if scope == "file" {
        PropertyTarget::File
    } else if scope.is_empty() {
        return Err("--scope cannot be empty".into());
    } else {
        PropertyTarget::Block(scope)
    };
    let session = open_patch_session(
        &note,
        || {
            notes_core::session::note_has_unsaved_draft(&vault, &data_dir, &note)
                .map_err(|error| error.to_string())
        },
        || VaultSession::open(&vault, &data_dir, |_| {}).map_err(|error| error.to_string()),
    )?;
    if toggle_task {
        return report_save_outcome(
            session
                .toggle_task(
                    &note,
                    &base,
                    match &target {
                        PropertyTarget::Block(block_id) => block_id,
                        PropertyTarget::File => unreachable!("task scope was checked above"),
                    },
                )
                .map_err(|error| error.to_string())?,
            &expected_revision,
            json,
        );
    }
    let key = key.ok_or("--key is required for a property patch")?;
    if remove {
        return report_save_outcome(
            session
                .patch_property(&note, &base, target, &key, PropertyPatch::Remove)
                .map_err(|error| error.to_string())?,
            &expected_revision,
            json,
        );
    }
    let value = serde_json::Value::String(value.ok_or("--value is required for a property patch")?);
    let replace = replace.map(serde_json::Value::String);
    let outcome = session
        .patch_property_confirmed(
            &note,
            &expected_revision,
            target,
            &key,
            value,
            replace.as_ref(),
        )
        .map_err(|error| error.to_string())?;
    match outcome {
        PropertyPatchOutcome::Saved { revision } => {
            if json {
                emit_json(serde_json::json!({"revision": revision.hash}))?;
            } else {
                println!("revision\t{}", revision.hash);
            }
        }
        PropertyPatchOutcome::Conflict { disk } => {
            return Err(CliError::Conflict(format!(
                "patch conflict: the patch was not applied; expected revision {expected_revision}, current disk revision {}",
                disk.hash
            )));
        }
        PropertyPatchOutcome::ConfirmationRequired { .. } => {
            return Err(
                "confirmation required; repeat with --replace set to the current value from the note"
                    .into(),
            );
        }
    }
    Ok(())
}

fn migrate_vault(
    vault_path: &Path,
    migration_id: &str,
    data_dir: &Path,
    apply: bool,
    json: bool,
) -> Result<(), CliError> {
    let vault = Vault::open(vault_path).map_err(|error| error.to_string())?;
    let report = if apply {
        migrate::apply(&vault, migration_id, data_dir)
    } else {
        migrate::plan(&vault, migration_id, data_dir)
    }
    .map_err(|error| error.to_string())?;
    if json {
        let output = serde_json::to_value(&report).map_err(|error| error.to_string())?;
        if report.status == "partial" {
            return Err(CliError::WithOutput {
                message: "migration was only partially applied".into(),
                output,
                exit_code: 2,
            });
        }
        emit_json(output)?;
    } else {
        println!("migration\t{}\t{}", report.id, report.status);
        for file in &report.files {
            println!(
                "file\t{}\t{}\t{}",
                quote(&file.path)?,
                file.before_hash,
                file.after_hash
            );
            for patch in &file.patches {
                println!(
                    "patch\t{}\t{}\t{}\t{}",
                    quote(&file.path)?,
                    patch.start,
                    patch.end,
                    quote(&patch.replacement)?
                );
            }
        }
        for change in &report.catalog_changes {
            let target = match &change.target {
                PropertyTarget::File => "file".to_string(),
                PropertyTarget::Block(id) => format!("block:{id}"),
            };
            let value = change
                .value
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|error| error.to_string())?
                .unwrap_or_default();
            println!(
                "catalog_change\t{}\t{}\t{}\t{}\t{}",
                quote(&change.path)?,
                quote(&target)?,
                quote(&change.key)?,
                quote(&change.operation)?,
                quote(&value)?
            );
        }
        for path in &report.applied {
            println!("applied\t{}", quote(path)?);
        }
        for skipped in &report.skipped {
            println!(
                "skipped\t{}\t{}",
                quote(&skipped.path)?,
                quote(&skipped.reason)?
            );
        }
        if report.status == "partial" {
            return Err(CliError::Conflict(
                "migration was only partially applied".into(),
            ));
        }
    }
    Ok(())
}

fn quote(value: &str) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

fn sync_settings(settings_dir: &Path) -> SyncSettings {
    SyncSettings::load(settings_dir)
}

fn validate_draft_source(
    vault: &Path,
    path: &Path,
    vault_identity: &str,
) -> Result<PathBuf, String> {
    let actual_identity = notes_core::read_vault_identity(vault)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "vault has no persisted identity for a draft backup".to_string())?;
    if actual_identity != vault_identity {
        return Err(format!(
            "--vault-id {vault_identity:?} does not match the vault identity {actual_identity:?}"
        ));
    }

    let path = path
        .canonicalize()
        .map_err(|error| format!("cannot resolve draft store {}: {error}", path.display()))?;
    let belongs_to_vault = path.is_file()
        && path.file_name() == Some(std::ffi::OsStr::new("drafts.sqlite"))
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == std::ffi::OsStr::new(vault_identity))
        && path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            == Some(std::ffi::OsStr::new(notes_core::identity::VAULTS_DIR));
    if !belongs_to_vault {
        return Err(format!(
            "draft store path does not belong to vault identity {vault_identity:?}: {}",
            path.display()
        ));
    }
    Ok(path)
}

fn app_store_path(
    vault: &Vault,
    path: &std::path::Path,
    settings: &SyncSettings,
) -> Result<PathBuf, String> {
    if !settings.problems.is_empty() {
        let mut problems = settings.problems.clone();
        problems.sort();
        return Err(format!("invalid sync settings: {}", problems.join("; ")));
    }
    let location =
        notes_core::index::inspect_storage_location(path, vault.root(), &settings.sync_roots);
    if location.inside_vault {
        return Err(format!(
            "app-owned SQLite files must be outside the vault: {}",
            location.path.display()
        ));
    }
    if location.unresolved_symlink {
        return Err(format!(
            "app-owned SQLite file path is an unresolved symlink: {}",
            location.path.display()
        ));
    }
    match location.filesystem {
        FilesystemKind::Network | FilesystemKind::Fuse => {
            return Err(format!(
                "app-owned SQLite files must be on a local filesystem: {}",
                location.path.display()
            ));
        }
        FilesystemKind::Local | FilesystemKind::Unknown => {}
    }
    if let Some((root, reason)) = location.sync_root {
        return Err(format!(
            "app-owned SQLite files must be outside sync root {} ({}): {reason}",
            root.display(),
            location.path.display()
        ));
    }
    Ok(location.path)
}

/// The reasons `notes_core::transfer` gives for entries it leaves out by design.
const DELIBERATE_SKIPS: [&str; 3] = [
    "an imported copy gets its own vault identity",
    "symbolic links are not followed",
    "not a regular file or folder",
];

fn normalize_import_report(
    mut report: notes_core::transfer::ImportReport,
) -> (notes_core::transfer::ImportReport, Option<String>) {
    let mismatched_count = report.mismatched.len();
    // Every other skip means a file that should have been copied was not.
    let failed_count = report
        .skipped
        .iter()
        .filter(|item| !DELIBERATE_SKIPS.contains(&item.reason.as_str()))
        .count();
    report.copied.sort();
    report
        .skipped
        .sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.reason.cmp(&b.reason)));
    report.renamed.sort();
    report.mismatched.sort();
    let failure = if mismatched_count != 0 {
        Some(format!(
            "transfer integrity verification failed for {mismatched_count} file(s)"
        ))
    } else if failed_count != 0 {
        Some(format!("transfer could not copy {failed_count} file(s)"))
    } else {
        None
    };
    (report, failure)
}

fn print_import_report_normalized(
    report: notes_core::transfer::ImportReport,
    failure: Option<String>,
) -> Result<(), String> {
    println!("copied\t{}", report.copied.len());
    for path in report.copied {
        println!("copied_path\t{}", quote(&path)?);
    }
    println!("skipped\t{}", report.skipped.len());
    for item in report.skipped {
        println!(
            "skipped_path\t{}\t{}",
            quote(&item.path)?,
            quote(&item.reason)?
        );
    }
    println!("renamed\t{}", report.renamed.len());
    for (from, to) in report.renamed {
        println!("renamed_path\t{}\t{}", quote(&from)?, quote(&to)?);
    }
    println!("mismatched\t{}", report.mismatched.len());
    for path in report.mismatched {
        println!("mismatched_path\t{}", quote(&path)?);
    }
    failure.map_or(Ok(()), Err)
}

fn print_import_report(report: notes_core::transfer::ImportReport) -> Result<(), String> {
    let (report, failure) = normalize_import_report(report);
    print_import_report_normalized(report, failure)
}

fn report_import(report: notes_core::transfer::ImportReport, json: bool) -> Result<(), CliError> {
    if !json {
        return print_import_report(report).map_err(Into::into);
    }
    let (report, failure) = normalize_import_report(report);
    let output = serde_json::json!({
        "ok": failure.is_none(),
        "report": serde_json::to_value(&report).map_err(|error| error.to_string())?,
    });
    if let Some(message) = failure {
        return Err(CliError::WithOutput {
            message,
            output,
            exit_code: 1,
        });
    }
    emit_json(output).map_err(Into::into)
}

fn print_catalog_conflicts(catalog: &Catalog, json: bool) -> Result<(), String> {
    let state = catalog.sync_state();
    let mut incomplete = state.incomplete_devices;
    let mut ambiguous = state.ambiguous_fingerprints;
    incomplete.sort();
    ambiguous.sort();

    let mut properties = catalog
        .all_app_properties()
        .into_iter()
        .filter(|entry| entry.state.conflicted)
        .collect::<Vec<_>>();
    properties.sort_by(|a, b| a.entity.cmp(&b.entity).then_with(|| a.key.cmp(&b.key)));
    let properties = properties
        .into_iter()
        .map(|entry| {
            let mut heads = entry.state.heads;
            heads.sort();
            (entry.entity, entry.key, heads)
        })
        .collect::<Vec<_>>();

    let events = catalog.events();
    let schema_ids = events
        .iter()
        .filter(|event| event.kind == "schema.version")
        .map(|event| event.entity.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let mut schema_conflicts = schema_ids
        .into_iter()
        .filter_map(|id| {
            let mut heads = catalog.schema_heads(&id);
            heads.sort();
            (heads.len() > 1).then_some((id, heads))
        })
        .collect::<Vec<_>>();
    schema_conflicts.sort_by(|a, b| a.0.cmp(&b.0));
    let count = incomplete.len() + ambiguous.len() + properties.len() + schema_conflicts.len();

    if json {
        return emit_json(serde_json::json!({
            "conflicts": count,
            "incomplete_devices": incomplete,
            "ambiguous_fingerprints": ambiguous,
            "property_conflicts": properties.iter().map(|(entity, key, heads)| serde_json::json!({
                "entity": entity,
                "key": key,
                "heads": heads,
            })).collect::<Vec<_>>(),
            "schema_conflicts": schema_conflicts.iter().map(|(id, heads)| serde_json::json!({
                "id": id,
                "heads": heads,
            })).collect::<Vec<_>>(),
        }));
    }

    println!("conflicts\t{count}");
    for device in incomplete {
        println!("incomplete_device\t{}", quote(&device)?);
    }
    for fingerprint in ambiguous {
        println!("ambiguous_fingerprint\t{}", quote(&fingerprint)?);
    }
    for (entity, key, heads) in properties {
        println!(
            "property_conflict\t{}\t{}\t{}",
            quote(&entity)?,
            quote(&key)?,
            serde_json::to_string(&heads).map_err(|error| error.to_string())?
        );
    }
    for (id, heads) in schema_conflicts {
        println!(
            "schema_conflict\t{}\t{}",
            quote(&id)?,
            serde_json::to_string(&heads).map_err(|error| error.to_string())?
        );
    }
    Ok(())
}

fn print_catalog_devices(catalog: &Catalog, json: bool) -> Result<(), String> {
    let mut devices = catalog
        .devices()
        .into_iter()
        .map(|device| {
            (
                device.device_id,
                device.retired,
                device.last_sequence,
                device.acknowledged_checkpoints,
            )
        })
        .collect::<Vec<_>>();
    devices.sort_by(|a, b| a.0.cmp(&b.0));
    if json {
        return emit_json(serde_json::json!({
            "devices": devices.iter().map(|(device_id, retired, last_sequence, acknowledged_checkpoints)| serde_json::json!({
                "device_id": device_id,
                "retired": retired,
                "last_sequence": last_sequence,
                "acknowledged_checkpoints": acknowledged_checkpoints,
            })).collect::<Vec<_>>(),
        }));
    }
    println!("device\tretired\tlast_sequence\tacknowledged_checkpoints");
    for (device_id, retired, last_sequence, acknowledged_checkpoints) in devices {
        println!(
            "{}\t{}\t{}\t{}",
            quote(&device_id)?,
            retired,
            last_sequence,
            serde_json::to_string(&acknowledged_checkpoints).map_err(|error| error.to_string())?
        );
    }
    Ok(())
}

fn doctor_report(
    vault: &Vault,
    index_path: &std::path::Path,
    settings_dir: &std::path::Path,
) -> Result<(bool, serde_json::Value, Vec<String>), String> {
    let settings = sync_settings(settings_dir);
    let mut failed = false;
    let mut lines = Vec::new();
    let mut sqlite_error = None;
    match notes_core::index::ensure_supported_sqlite_version() {
        Ok(()) => lines.push("sqlite\tsupported".into()),
        Err(error) => {
            let error = error.to_string();
            lines.push(format!("sqlite\tunsupported\t{}", quote(&error)?));
            sqlite_error = Some(error);
            failed = true;
        }
    }
    let mut settings_problems = settings.problems.clone();
    settings_problems.sort();
    failed |= !settings_problems.is_empty();
    for problem in &settings_problems {
        lines.push(format!("sync_settings\tignored\t{}", quote(problem)?));
    }

    let draft_path = index_path.with_file_name("drafts.sqlite");
    let mut storage = Vec::new();
    for (name, path) in [("index", index_path), ("drafts", draft_path.as_path())] {
        let location =
            notes_core::index::inspect_storage_location(path, vault.root(), &settings.sync_roots);
        let filesystem = match location.filesystem {
            FilesystemKind::Local => "local",
            FilesystemKind::Network => "network",
            FilesystemKind::Fuse => "fuse",
            FilesystemKind::Unknown => "unknown",
        };
        let state = if location.unresolved_symlink {
            "unresolved_symlink"
        } else if location.inside_vault {
            "inside_vault"
        } else {
            "outside_vault"
        };
        let path_text = location.path.to_string_lossy().into_owned();
        lines.push(format!(
            "storage\t{name}\t{state}\t{filesystem}\t{}",
            quote(&path_text)?
        ));
        if location.inside_vault
            || location.unresolved_symlink
            || matches!(
                location.filesystem,
                FilesystemKind::Network | FilesystemKind::Fuse
            )
            || location.sync_root.is_some()
        {
            failed = true;
        }
        let sync_root = if let Some((root, reason)) = location.sync_root {
            let root = root.to_string_lossy().into_owned();
            lines.push(format!(
                "sync_root\t{name}\t{}\t{}",
                quote(&root)?,
                quote(&reason)?
            ));
            Some(serde_json::json!({"path": root, "reason": reason}))
        } else {
            None
        };
        storage.push(serde_json::json!({
            "name": name,
            "location": state,
            "filesystem": filesystem,
            "path": path_text,
            "sync_root": sync_root,
        }));
    }

    let mut encodings = Vec::new();
    let mut notes = vault
        .notes()
        .map(|entry| entry.path.clone())
        .collect::<Vec<_>>();
    notes.sort();
    for path in notes {
        match vault.read_note_source(&path) {
            Ok(source) => {
                let status = if source.lossy {
                    "invalid_utf8"
                } else {
                    "valid_utf8"
                };
                lines.push(format!("encoding\t{}\t{status}", quote(&path)?));
                encodings.push(serde_json::json!({"path": path, "status": status}));
            }
            Err(error) => {
                let error = error.to_string();
                lines.push(format!(
                    "encoding\t{}\tunavailable\t{}",
                    quote(&path)?,
                    quote(&error)?
                ));
                encodings.push(
                    serde_json::json!({"path": path, "status": "unavailable", "error": error}),
                );
                failed = true;
            }
        }
    }

    let mut vault_diagnostics = Vec::new();
    let mut diagnostics = vault.diagnostics();
    diagnostics.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| format!("{:?}", a.kind).cmp(&format!("{:?}", b.kind)))
            .then_with(|| a.message.cmp(&b.message))
    });
    for diagnostic in diagnostics {
        if matches!(
            diagnostic.kind,
            notes_core::vault::DiagnosticKind::UnreadableFolder
                | notes_core::vault::DiagnosticKind::UnreadableFile
        ) {
            failed = true;
        }
        if diagnostic.kind != notes_core::vault::DiagnosticKind::NotUtf8 {
            lines.push(format!(
                "vault_diagnostic\t{}\t{:?}\t{}",
                quote(&diagnostic.path)?,
                diagnostic.kind,
                quote(&diagnostic.message)?
            ));
            vault_diagnostics.push(serde_json::json!({
                "path": diagnostic.path,
                "kind": format!("{:?}", diagnostic.kind),
                "message": diagnostic.message,
            }));
        }
    }
    let report = serde_json::json!({
        "ok": !failed,
        "sqlite": {"supported": sqlite_error.is_none(), "error": sqlite_error},
        "sync_settings": settings_problems,
        "storage": storage,
        "encodings": encodings,
        "vault_diagnostics": vault_diagnostics,
    });
    Ok((failed, report, lines))
}

fn print_doctor(
    vault: &Vault,
    index_path: &std::path::Path,
    settings_dir: &std::path::Path,
) -> Result<bool, String> {
    let (failed, _, lines) = doctor_report(vault, index_path, settings_dir)?;
    for line in lines {
        println!("{line}");
    }
    Ok(failed)
}

fn rebuild_index(
    vault_path: &std::path::Path,
    index_path: &std::path::Path,
    settings_dir: &std::path::Path,
    json: bool,
) -> Result<(), CliError> {
    let vault = Vault::open(vault_path).map_err(|error| error.to_string())?;
    let settings = sync_settings(settings_dir);
    let index_path = app_store_path(&vault, index_path, &settings)?;
    if index_path.exists()
        && notes_core::index::current_schema_is_complete_for_rebuild(&index_path)
            .map_err(|error| error.to_string())?
            == Some(false)
    {
        return Err("index schema is incomplete; refusing to rebuild".into());
    }
    notes_core::index::ensure_replaceable_index(&index_path).map_err(|error| error.to_string())?;
    let state_path = Catalog::device_state_path_for(&index_path);
    let state_path = app_store_path(&vault, &state_path, &settings)?;
    let (mut index, recovered) = Index::open(&index_path).map_err(|error| error.to_string())?;
    // Vocabulary packs are device-local app data, so a rebuild reads them like a session does:
    // from the data folder that holds the index, else the folder holding sync.json.
    let data_dir = notes_core::identity::data_dir_for_store_file(&index_path)
        .unwrap_or_else(|| settings_dir.to_path_buf());
    index.set_vocab_dir(Some(data_dir.join("vocab")));
    let catalog = Catalog::open(vault.root(), &state_path).map_err(|error| error.to_string())?;
    catalog.set_event_layout(EventLayout::for_vault(vault.root(), &settings.sync_roots));
    let report = index
        .rebuild_with_catalog(&vault, &catalog)
        .map_err(|error| error.to_string())?;
    let mut unreadable = vault
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| {
            matches!(
                diagnostic.kind,
                notes_core::vault::DiagnosticKind::UnreadableFolder
                    | notes_core::vault::DiagnosticKind::UnreadableFile
            )
        })
        .collect::<Vec<_>>();
    unreadable.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.message.cmp(&b.message)));
    let output = serde_json::json!({
        "ok": unreadable.is_empty(),
        "status": "rebuilt",
        "added": report.added.len(),
        "changed": report.changed.len(),
        "unchanged": report.unchanged,
        "hashed": report.hashed,
        "identity_reviews": report.identity_reviews.len(),
        "recovered": recovered,
        "unreadable": unreadable.iter().map(|diagnostic| serde_json::json!({
            "path": diagnostic.path,
            "message": diagnostic.message,
        })).collect::<Vec<_>>(),
    });
    if !unreadable.is_empty() {
        let message = format!(
            "index rebuild encountered {} unreadable vault entry(ies)",
            unreadable.len()
        );
        if json {
            return Err(CliError::WithOutput {
                message,
                output,
                exit_code: 1,
            });
        }
    }
    if json {
        return emit_json(output).map_err(Into::into);
    }
    if let Some(reason) = recovered {
        println!("index_recovered\t{}", quote(&reason)?);
    }
    println!("status\trebuilt");
    println!("added\t{}", report.added.len());
    println!("changed\t{}", report.changed.len());
    println!("unchanged\t{}", report.unchanged);
    println!("hashed\t{}", report.hashed);
    println!("identity_reviews\t{}", report.identity_reviews.len());
    for diagnostic in &unreadable {
        println!(
            "unreadable\t{}\t{}",
            quote(&diagnostic.path)?,
            quote(&diagnostic.message)?
        );
    }
    if !unreadable.is_empty() {
        return Err(format!(
            "index rebuild encountered {} unreadable vault entry(ies)",
            unreadable.len()
        )
        .into());
    }
    Ok(())
}

fn inspect_index(
    vault_path: &std::path::Path,
    index_path: &std::path::Path,
    settings_dir: &std::path::Path,
    json: bool,
) -> Result<(), CliError> {
    let vault = Vault::open(vault_path).map_err(|error| error.to_string())?;
    let settings = sync_settings(settings_dir);
    let index_path = app_store_path(&vault, index_path, &settings)?;
    if !index_path.exists() {
        if json {
            emit_json(serde_json::json!({
                "status": "missing",
                "path": index_path.to_string_lossy(),
            }))?;
        } else {
            println!("status\tmissing");
            println!("path\t{}", quote(&index_path.to_string_lossy())?);
        }
        return Ok(());
    }
    if notes_core::index::current_schema_is_complete(&index_path)
        .map_err(|error| error.to_string())?
        == Some(false)
    {
        if json {
            emit_json(serde_json::json!({
                "status": "not_ready",
                "path": index_path.to_string_lossy(),
                "reason": "incomplete_schema",
            }))?;
        } else {
            println!("status\tnot_ready");
            println!("path\t{}", quote(&index_path.to_string_lossy())?);
            println!("reason\tincomplete_schema");
        }
        return Ok(());
    }
    let _reader = IndexReader::open(&index_path).map_err(|error| error.to_string())?;
    let size = std::fs::metadata(&index_path)
        .map_err(|error| format!("cannot inspect index file: {error}"))?
        .len();
    if json {
        emit_json(serde_json::json!({
            "status": "ready",
            "path": index_path.to_string_lossy(),
            "bytes": size,
        }))?;
    } else {
        println!("status\tready");
        println!("path\t{}", quote(&index_path.to_string_lossy())?);
        println!("bytes\t{size}");
    }
    Ok(())
}

fn checkpoint_catalog(
    vault_path: &std::path::Path,
    index_path: &std::path::Path,
    settings_dir: &std::path::Path,
    json: bool,
) -> Result<(), CliError> {
    let vault = Vault::open(vault_path).map_err(|error| error.to_string())?;
    let settings = sync_settings(settings_dir);
    let index_path = app_store_path(&vault, index_path, &settings)?;
    let state_path = Catalog::device_state_path_for(&index_path);
    let state_path = app_store_path(&vault, &state_path, &settings)?;
    // A new device state would register another device that never acknowledges
    // checkpoints, so a mistyped --index must not create one.
    if !state_path.is_file() {
        return Err(format!(
            "no device state beside the index: {}; open the vault in the app or run \
             `notes index rebuild` first",
            state_path.display()
        )
        .into());
    }
    let catalog = Catalog::open(vault.root(), &state_path).map_err(|error| error.to_string())?;
    catalog.set_event_layout(EventLayout::for_vault(vault.root(), &settings.sync_roots));
    let hash = catalog
        .checkpoint_now()
        .map_err(|error| error.to_string())?;
    if json {
        emit_json(serde_json::json!({"checkpoint": hash}))?;
    } else {
        println!("checkpoint\t{hash}");
    }
    Ok(())
}

fn run(cli: Cli) -> Result<(), CliError> {
    let json = cli.json;
    match cli.command {
        Command::Ref { command } => reference::run(command, json)?,
        Command::Validate { vault, strict } => {
            let vault = Vault::open(&vault).map_err(|e| e.to_string())?;
            let report = notes_core::index::validate_vault(&vault).map_err(|e| e.to_string())?;
            let strict_failure = strict
                && report
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.severity != Some(DiagnosticSeverity::Info));
            if json {
                let output = serde_json::json!({"diagnostics": report.diagnostics});
                if strict_failure {
                    return Err(CliError::WithOutput {
                        message: "validation errors found".into(),
                        output,
                        exit_code: 1,
                    });
                }
                emit_json(output)?;
            } else {
                print_validation_report(&report.diagnostics, false)?;
                if strict_failure {
                    return Err("validation errors found".into());
                }
            }
        }
        Command::Tree { vault } => {
            let v = open(&vault)?;
            if json {
                emit_json(serde_json::to_value(v.entries()).map_err(|error| error.to_string())?)?;
            } else {
                for e in v.entries() {
                    let slash = if e.kind == EntryKind::Folder { "/" } else { "" };
                    println!("{}{}{}", "  ".repeat(e.depth as usize), e.name, slash);
                }
            }
        }
        Command::Search {
            vault,
            query,
            index,
            limit,
        } => {
            let v = open(&vault)?;
            let index = open_index(&v, &index)?;
            let t = Instant::now();
            let hits = search(&v, &index, &query, limit).map_err(|e| e.to_string())?;
            if !json {
                eprintln!(
                    "{} hits in {:.2} ms",
                    hits.len(),
                    t.elapsed().as_secs_f64() * 1000.0
                );
            }
            if json {
                emit_json(serde_json::to_value(&hits).map_err(|error| error.to_string())?)?;
            } else {
                for h in hits {
                    match h.line {
                        Some(l) => println!("{}:{}  {}", h.path, l, h.snippet),
                        None => println!("{}", h.path),
                    }
                }
            }
        }
        Command::Query {
            vault,
            view_id,
            index,
            expr,
            scope,
            request_file,
            focus,
            cursor,
            page_size,
            today,
        } => {
            let v = open(&vault)?;
            let index = open_index(&v, &index)?;
            if let Some(request_file) = request_file {
                let request_bytes = std::fs::read(&request_file)
                    .map_err(|_| "cannot read the query request file".to_string())?;
                let request: QueryRequest = serde_json::from_slice(&request_bytes)
                    .map_err(|e| format!("invalid QueryRequest JSON: {e}"))?;
                let page = index.query(&v, &request).map_err(|e| e.to_string())?;
                print_query_page(&page, json)?;
            } else {
                let request = view_request(
                    view_id,
                    expr,
                    scope.unwrap_or(ScopeArg::Notes).into(),
                    focus,
                    cursor,
                    page_size,
                    today,
                )?;
                let result = index
                    .run_saved_view(&v, &request)
                    .map_err(|e| e.to_string())?;
                print_view_result(&result, json)?;
            }
        }
        Command::Patch {
            vault,
            note,
            data_dir,
            scope,
            key,
            value,
            remove,
            toggle_task,
            rev,
            replace,
        } => patch_note(
            PatchOptions {
                vault,
                note,
                data_dir,
                scope,
                key,
                value,
                remove,
                toggle_task,
                expected_revision: rev,
                replace,
            },
            json,
        )?,
        Command::Migrate {
            vault,
            migration_id,
            data_dir,
            apply,
        } => migrate_vault(&vault, &migration_id, &data_dir, apply, json)?,
        Command::Context {
            vault,
            context_id,
            note_path,
            index,
        } => {
            let vault = open(&vault)?;
            let index = open_index(&vault, &index)?;
            let packet = context::compile(
                &vault,
                &index,
                &ContextRequest {
                    context_id,
                    note_path,
                },
            )
            .map_err(|error| error.to_string())?;
            if json {
                emit_json(serde_json::to_value(packet).map_err(|error| error.to_string())?)?;
            } else {
                print!("{}", packet.text);
            }
        }
        Command::GraphExport {
            vault,
            index,
            format,
            include_inferred,
            base,
            context_file,
            lint,
        } => {
            if format == "trig-1.1" {
                if context_file.is_some() || lint.is_some() {
                    return Err("--context-file and --lint do not apply to trig-1.1".into());
                }
                let vault = open(&vault)?;
                let index = open_index(&vault, &index)?;
                naming::trig(&vault, &index, base, include_inferred)?;
                return Ok(());
            }
            let format =
                notes_core::semantic_export::GraphFormat::parse(&format).ok_or_else(|| {
                    format!(
                        "unknown export format '{format}'; use csv-edges, turtle-1.1, json-ld-1.1 or trig-1.1"
                    )
                })?;
            if let Some(lint) = &lint
                && lint != "skos"
            {
                return Err(format!("unknown lint '{lint}'; only 'skos' exists").into());
            }
            let context = context_file
                .map(|path| {
                    notes_core::semantic_export::load_cached_context(&path)
                        .map_err(|error| error.to_string())
                })
                .transpose()?;
            let vault = open(&vault)?;
            let index = open_index(&vault, &index)?;
            let mut options = naming::graph_options(&vault, &index, base)?;
            options.context = context;
            let edges = index
                .export_edges(include_inferred)
                .map_err(|error| error.to_string())?;
            let text = notes_core::semantic_export::render(&edges, format, &options)
                .map_err(|error| error.to_string())?;
            print!("{text}");
            if lint.is_some() {
                let predicates = notes_core::predicates::PredicateRegistry::load(vault.root())
                    .map_err(|error| error.to_string())?;
                let mut findings = index
                    .skos_label_findings()
                    .map_err(|error| error.to_string())?;
                findings.extend(notes_core::semantic_export::skos_graph_findings(
                    &edges,
                    &options.predicate_iris,
                    &predicates,
                ));
                for finding in findings {
                    eprintln!(
                        "lint\t{}\t{}\t{}",
                        finding.code, finding.severity, finding.message
                    );
                }
            }
        }
        Command::MappingCoverage { vault, index } => {
            let vault = open(&vault)?;
            let index = open_index(&vault, &index)?;
            let coverage = naming::coverage(&vault, &index)?;
            if json {
                emit_json(serde_json::to_value(&coverage).map_err(|e| e.to_string())?)?;
            } else {
                naming::print_coverage(&coverage);
            }
        }
        Command::NoteId {
            vault,
            note,
            index,
            base,
        } => {
            let vault = open(&vault)?;
            let index = open_index(&vault, &index)?;
            naming::note_id(&vault, &index, &note, base, json)?;
        }
        Command::Render { vault, note } => {
            let v = open(&vault)?;
            let r = v.render_note(&note).map_err(|e| e.to_string())?;
            if json {
                emit_json(serde_json::json!({
                    "path": r.path,
                    "html": r.html,
                    "bytes": r.bytes,
                    "lossy": r.lossy,
                }))?;
            } else {
                eprintln!("rendered {} bytes in {:.2} ms", r.bytes, r.render_ms);
                println!("{}", r.html);
            }
        }
        Command::Index { command } => match command {
            IndexCommand::Rebuild {
                vault,
                index,
                settings_dir,
            } => rebuild_index(&vault, &index, &settings_dir, json)?,
            IndexCommand::Status {
                vault,
                index,
                settings_dir,
            } => inspect_index(&vault, &index, &settings_dir, json)?,
        },
        Command::Transfer { command } => {
            match command {
                TransferCommand::Import {
                    source,
                    destination,
                } => report_import(
                    import_vault(&source, &destination).map_err(|error| error.to_string())?,
                    json,
                )?,
                TransferCommand::Export { vault, destination } => report_import(
                    export_obsidian(&vault, &destination).map_err(|error| error.to_string())?,
                    json,
                )?,
                TransferCommand::Backup {
                    vault,
                    destination,
                    exclude_data_model,
                    exclude_catalog,
                    exclude_themes_and_rules,
                    exclude_views,
                    exclude_layouts_and_keymap,
                    exclude_migrations_and_contexts,
                    exclude_yrs_logs,
                    drafts,
                    vault_id,
                } => {
                    let draft_path = drafts
                        .as_deref()
                        .zip(vault_id.as_deref())
                        .map(|(path, vault_identity)| {
                            validate_draft_source(&vault, path, vault_identity)
                        })
                        .transpose()?;
                    let draft_source = draft_path.as_deref().zip(vault_id.as_deref()).map(
                        |(path, vault_identity)| DraftSource {
                            path,
                            vault_identity,
                        },
                    );
                    let report = backup_workspace_with_drafts(
                        &vault,
                        &destination,
                        BackupOptions {
                            data_model: !exclude_data_model,
                            catalog: !exclude_catalog,
                            themes_and_rules: !exclude_themes_and_rules,
                            views: !exclude_views,
                            layouts_and_keymap: !exclude_layouts_and_keymap,
                            migrations_and_contexts: !exclude_migrations_and_contexts,
                            yrs_logs: !exclude_yrs_logs,
                            drafts: draft_source.is_some(),
                        },
                        draft_source,
                    )
                    .map_err(|error| error.to_string())?;
                    let mut files = report.files;
                    files.sort_by(|a, b| a.path.cmp(&b.path));
                    if json {
                        emit_json(serde_json::json!({
                            "manifest_blake3": report.manifest_blake3,
                            "files": files,
                        }))?;
                    } else {
                        println!("manifest\t{}", report.manifest_blake3);
                        println!("files\t{}", files.len());
                        for file in files {
                            println!(
                                "file\t{}\t{}\t{}",
                                quote(&file.path)?,
                                file.size,
                                file.blake3
                            );
                        }
                    }
                }
            }
        }
        Command::Css { command } => run_css(command, json)?,
        Command::Catalog { command } => match command {
            CatalogCommand::Checkpoint {
                vault,
                index,
                settings_dir,
            } => checkpoint_catalog(&vault, &index, &settings_dir, json)?,
            CatalogCommand::Conflicts { vault } => {
                let vault = Vault::open(&vault).map_err(|error| error.to_string())?;
                let catalog =
                    Catalog::open_read_only(vault.root()).map_err(|error| error.to_string())?;
                print_catalog_conflicts(&catalog, json)?;
            }
            CatalogCommand::Devices { vault } => {
                let vault = Vault::open(&vault).map_err(|error| error.to_string())?;
                let catalog =
                    Catalog::open_read_only(vault.root()).map_err(|error| error.to_string())?;
                print_catalog_devices(&catalog, json)?;
            }
        },
        Command::Doctor {
            vault,
            index,
            settings_dir,
        } => {
            let vault = Vault::open(&vault).map_err(|error| error.to_string())?;
            if json {
                let (failed, output, _) = doctor_report(&vault, &index, &settings_dir)?;
                if failed {
                    return Err(CliError::WithOutput {
                        message: "doctor found storage or file-read errors".into(),
                        output,
                        exit_code: 1,
                    });
                }
                emit_json(output)?;
            } else if print_doctor(&vault, &index, &settings_dir)? {
                return Err("doctor found storage or file-read errors".into());
            }
        }
    }
    Ok(())
}

fn exit_for_error(error: CliError, json: bool) -> ExitCode {
    let (message, exit_code, output) = match error {
        CliError::Failure(message) => (message, 1, None),
        CliError::Conflict(message) => (message, 2, None),
        CliError::WithOutput {
            message,
            output,
            exit_code,
        } => (message, exit_code, Some(output)),
    };
    if json {
        let value = match output {
            Some(serde_json::Value::Object(mut output)) => {
                output.insert("exit_code".into(), exit_code.into());
                serde_json::Value::Object(output)
            }
            Some(output) => serde_json::json!({
                "output": output,
                "exit_code": exit_code,
            }),
            None => serde_json::json!({
                "error": message,
                "exit_code": exit_code,
            }),
        };
        let _ = emit_json(value);
    } else {
        eprintln!("error: {message}");
    }
    ExitCode::from(exit_code)
}

fn main() -> ExitCode {
    let json_requested = std::env::args_os()
        .skip(1)
        .any(|argument| argument == std::ffi::OsStr::new("--json"));
    // Map bad arguments to invalid input (1); exit code 2 is reserved for conflicts.
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            // `--help` and `--version` arrive as errors that print to stdout.
            if !error.use_stderr() {
                let _ = error.print();
                return ExitCode::SUCCESS;
            }
            if json_requested {
                let value = serde_json::json!({
                    "error": "invalid_arguments",
                    "message": error.to_string(),
                    "exit_code": 1,
                });
                let _ = emit_json(value);
                return ExitCode::FAILURE;
            }
            let _ = error.print();
            return ExitCode::FAILURE;
        }
    };
    let json = cli.json;
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => exit_for_error(error, json),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "notes-cli-doctor-{}-{unique}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn patch_session_checks_for_a_draft_after_opening_the_session() {
        let draft_exists = std::cell::Cell::new(false);
        let result = open_patch_session(
            "Alpha.md",
            || Ok(draft_exists.get()),
            || {
                draft_exists.set(true);
                Ok(())
            },
        );

        match result {
            Err(CliError::Failure(message)) => {
                assert!(message.contains("note_has_unsaved_draft"));
                assert!(message.contains("Alpha.md"));
            }
            _ => panic!("a draft created while opening the session must block the patch"),
        }
    }

    #[test]
    fn doctor_reports_a_note_that_disappears_after_the_vault_scan() {
        let temp = TestDirectory::new();
        let vault_path = temp.0.join("vault");
        std::fs::create_dir(&vault_path).unwrap();
        std::fs::write(vault_path.join("Alpha.md"), "A neutral entry.\n").unwrap();

        let vault = Vault::open(&vault_path).unwrap();
        std::fs::remove_file(vault_path.join("Alpha.md")).unwrap();

        let (failed, report, _) =
            doctor_report(&vault, &temp.0.join("index.sqlite"), &temp.0).unwrap();
        assert!(failed);
        assert_eq!(report["encodings"][0]["status"], "unavailable");
        assert!(print_doctor(&vault, &temp.0.join("index.sqlite"), &temp.0).unwrap());
    }

    #[test]
    fn import_report_with_mismatched_files_returns_an_error() {
        let report = notes_core::transfer::ImportReport {
            mismatched: vec!["Alpha.md".into()],
            ..Default::default()
        };

        assert!(print_import_report(report).is_err());
    }

    #[test]
    fn import_report_with_write_zero_returns_an_error() {
        use std::io::Write as _;

        struct ZeroWriter;
        impl std::io::Write for ZeroWriter {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Ok(0)
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let source = ZeroWriter.write_all(b"content").unwrap_err();
        assert_eq!(source.kind(), std::io::ErrorKind::WriteZero);
        let report = notes_core::transfer::ImportReport {
            skipped: vec![notes_core::transfer::TransferItem {
                path: "Alpha.md".into(),
                reason: source.to_string(),
            }],
            ..Default::default()
        };

        assert!(print_import_report(report).is_err());
    }
}
