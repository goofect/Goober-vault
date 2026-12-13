//! notes: the core without a window. Patches use the core's revision-checked save path.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use notes_core::index::IndexReader;
use notes_core::metadata::{DiagnosticSeverity, PropertyPatch, PropertyTarget, WorkspaceProblem};
use notes_core::query::{QueryPage, QueryRequest};
use notes_core::session::PropertyPatchOutcome;
use notes_core::{
    EntryKind, Revision, SaveOutcome, Vault, VaultSession, census::census, search::search,
};

#[derive(Parser)]
#[command(name = "notes", version, about = "Tools over a vault folder")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate the vault through the core's parser, schemas, predicates, and catalog.
    Validate {
        vault: PathBuf,
        /// Print the deterministic diagnostic report as JSON.
        #[arg(long)]
        json: bool,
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
    /// Run a typed metadata query from a JSON QueryRequest against an existing index.
    Query {
        vault: PathBuf,
        /// Existing per-user index file.
        #[arg(long)]
        index: PathBuf,
        /// Path to a JSON QueryRequest file.
        #[arg(long = "request-file")]
        request_file: PathBuf,
        /// Print the stable QueryPage JSON shape instead of a readable table.
        #[arg(long)]
        json: bool,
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
    /// Render one note to sanitised HTML.
    Render {
        vault: PathBuf,
        /// Path relative to the vault, e.g. "Group/Entry.md".
        note: String,
    },
    /// Count which Markdown syntax the vault uses.
    Census {
        vault: PathBuf,
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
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

fn print_query_page(page: &QueryPage, json: bool) -> Result<(), String> {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(page).map_err(|e| e.to_string())?
        );
        return Ok(());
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

fn print_validation_report(diagnostics: &[WorkspaceProblem], json: bool) -> Result<(), String> {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({"diagnostics": diagnostics}))
                .map_err(|e| e.to_string())?
        );
        return Ok(());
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

fn report_save_outcome(outcome: SaveOutcome, expected_revision: &str) -> Result<(), CliError> {
    match outcome {
        SaveOutcome::Saved { revision } => println!("revision\t{}", revision.hash),
        SaveOutcome::Conflict { disk } => {
            return Err(CliError::Conflict(format!(
                "patch conflict: expected {expected_revision}, current {}",
                disk.hash
            )));
        }
    }
    Ok(())
}

fn patch_note(options: PatchOptions) -> Result<(), CliError> {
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
    let session =
        VaultSession::open(&vault, &data_dir, |_| {}).map_err(|error| error.to_string())?;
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
        );
    }
    let key = key.ok_or("--key is required for a property patch")?;
    if remove {
        return report_save_outcome(
            session
                .patch_property(&note, &base, target, &key, PropertyPatch::Remove)
                .map_err(|error| error.to_string())?,
            &expected_revision,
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
        PropertyPatchOutcome::Saved { revision } => println!("revision\t{}", revision.hash),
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

fn run(cli: Cli) -> Result<(), CliError> {
    match cli.command {
        Command::Validate {
            vault,
            json,
            strict,
        } => {
            let vault = Vault::open(&vault).map_err(|e| e.to_string())?;
            let report = notes_core::index::validate_vault(&vault).map_err(|e| e.to_string())?;
            print_validation_report(&report.diagnostics, json)?;
            if strict
                && report
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.severity != Some(DiagnosticSeverity::Info))
            {
                return Err("validation errors found".into());
            }
        }
        Command::Tree { vault } => {
            let v = open(&vault)?;
            for e in v.entries() {
                let slash = if e.kind == EntryKind::Folder { "/" } else { "" };
                println!("{}{}{}", "  ".repeat(e.depth as usize), e.name, slash);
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
            eprintln!(
                "{} hits in {:.2} ms",
                hits.len(),
                t.elapsed().as_secs_f64() * 1000.0
            );
            for h in hits {
                match h.line {
                    Some(l) => println!("{}:{}  {}", h.path, l, h.snippet),
                    None => println!("{}", h.path),
                }
            }
        }
        Command::Query {
            vault,
            index,
            request_file,
            json,
        } => {
            let v = open(&vault)?;
            let index = open_index(&v, &index)?;
            let request_bytes = std::fs::read(&request_file)
                .map_err(|_| "cannot read the query request file".to_string())?;
            let request: QueryRequest = serde_json::from_slice(&request_bytes)
                .map_err(|e| format!("invalid QueryRequest JSON: {e}"))?;
            let page = index.query(&v, &request).map_err(|e| e.to_string())?;
            print_query_page(&page, json)?;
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
        } => patch_note(PatchOptions {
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
        })?,
        Command::Render { vault, note } => {
            let v = open(&vault)?;
            let r = v.render_note(&note).map_err(|e| e.to_string())?;
            eprintln!("rendered {} bytes in {:.2} ms", r.bytes, r.render_ms);
            println!("{}", r.html);
        }
        Command::Census { vault, json } => {
            let v = open(&vault)?;
            let c = census(&v);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            println!("{:<22} {:>12} {:>8}", "FEATURE", "OCCURRENCES", "NOTES");
            for (name, f) in &c.features {
                println!("{:<22} {:>12} {:>8}", name, f.occurrences, f.notes);
            }
            let list = |title: &str, m: &std::collections::BTreeMap<String, u64>| {
                if !m.is_empty() {
                    let mut v: Vec<_> = m.iter().collect();
                    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
                    let s: Vec<_> = v.iter().take(15).map(|(k, n)| format!("{k} {n}")).collect();
                    println!("\n{title}: {}", s.join(", "));
                }
            };
            list("Code languages", &c.code_languages);
            list("Callout types", &c.callout_types);
            list("Frontmatter keys", &c.frontmatter_keys);
            list("Attachment types", &c.attachment_types);
            if let Some((p, b)) = &c.largest_note {
                println!("\nLargest note: {p} ({:.1} KB)", *b as f64 / 1e3);
            }
            if !c.notes_over_50k_words.is_empty() {
                println!(
                    "Notes over 50,000 words: {}",
                    c.notes_over_50k_words.join(", ")
                );
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    // Map bad arguments to invalid input (1); exit code 2 is reserved for conflicts.
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let _ = error.print();
            // `--help` and `--version` arrive as errors that print to stdout.
            return if error.use_stderr() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
        }
    };
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliError::Failure(e)) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
        Err(CliError::Conflict(e)) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}
