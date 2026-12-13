//! notes: the core without a window. Read-only: no subcommand writes to the vault.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use notes_core::index::IndexReader;
use notes_core::metadata::{DiagnosticSeverity, WorkspaceProblem};
use notes_core::query::{QueryPage, QueryRequest};
use notes_core::{EntryKind, Vault, census::census, search::search};

#[derive(Parser)]
#[command(name = "notes", version, about = "Read-only tools over a vault folder")]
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

fn run(cli: Cli) -> Result<(), String> {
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
    // Not `parse()`: clap exits 2 on bad arguments, and 2 means a conflict here.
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
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
