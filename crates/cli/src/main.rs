//! notes-cli: the core without a window. Read-only: no subcommand writes to the vault.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use notes_core::{EntryKind, VaultSession, census::census};

#[derive(Parser)]
#[command(
    name = "notes-cli",
    version,
    about = "Read-only tools over a vault folder"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the vault's tree in display order.
    Tree { vault: PathBuf },
    /// Search names and note text.
    Search {
        vault: PathBuf,
        query: String,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Render one note to sanitised HTML.
    Render {
        vault: PathBuf,
        /// Path relative to the vault, e.g. "Projects/Plan.md".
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

fn open(path: &PathBuf) -> Result<VaultSession, String> {
    let index_dir = std::env::temp_dir().join("notes-cli-index");
    let v = VaultSession::open(path, &index_dir, |_| {}).map_err(|e| e.to_string())?;
    let i = v.info();
    eprintln!(
        "opened {}: {} notes, {} attachments, {} folders, {:.1} MB of notes in {:.1} ms",
        i.root,
        i.note_count,
        i.attachment_count,
        i.folder_count,
        i.note_bytes as f64 / 1e6,
        i.scan_ms
    );
    Ok(v)
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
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
            limit,
        } => {
            let v = open(&vault)?;
            let t = Instant::now();
            let hits = v.search(&query, limit).map_err(|e| e.to_string())?;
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
        Command::Render { vault, note } => {
            let v = open(&vault)?;
            let r = v.render_note(&note).map_err(|e| e.to_string())?;
            eprintln!("rendered {} bytes in {:.2} ms", r.bytes, r.render_ms);
            println!("{}", r.html);
        }
        Command::Census { vault, json } => {
            let v = open(&vault)?;
            let vault = v.vault();
            let c = census(&vault);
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
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
