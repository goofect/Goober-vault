//! Layer: front end. `notes ref`: the Encyclopedia Library (W8) from the command line.
//! Works are added and indexed into the same per-user data folder the desktop app uses.

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Subcommand;
use notes_library::{
    AddWorkRequest, ContextMode, Library, LibraryHit, SearchRequest, SuggestRequest, note_context,
};

#[derive(Subcommand)]
pub(crate) enum RefCommand {
    /// Add a folder of articles or an EPUB file and index it before returning.
    Add {
        source: PathBuf,
        /// Per-user data folder shared with the desktop app.
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
        /// Index titles, aliases and leads only.
        #[arg(long)]
        light: bool,
        /// Give up waiting for indexing after this many seconds; indexing resumes next time.
        #[arg(long, default_value_t = 3600)]
        timeout: u64,
    },
    /// List the works in the library.
    Works {
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
    },
    /// Search every work for articles.
    Search {
        query: String,
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
        /// Only this work (repeatable).
        #[arg(long = "work")]
        works: Vec<String>,
        /// Only articles in this category.
        #[arg(long)]
        category: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Suggest articles for a note, as the Reference panel does.
    Suggest {
        vault: PathBuf,
        /// Path relative to the vault.
        note: String,
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
        /// follow-cursor, whole-note, or selection (with --line as the cursor).
        #[arg(long, default_value = "whole-note")]
        mode: String,
        /// 1-based cursor line for follow-cursor.
        #[arg(long)]
        line: Option<u32>,
        #[arg(long, default_value_t = 8)]
        limit: u32,
    },
}

fn open(data_dir: &Path, index: bool) -> Result<Library, String> {
    // Checked before anything is created: the library database never lives in a vault.
    let full = std::path::absolute(data_dir).map_err(|error| error.to_string())?;
    let real = full
        .ancestors()
        .find_map(|folder| folder.canonicalize().ok())
        .unwrap_or_default();
    if real
        .ancestors()
        .any(|folder| folder.join(".notes-app").is_dir() || folder.join(".obsidian").is_dir())
    {
        return Err("the data folder cannot live inside a vault".into());
    }
    Library::open_with(data_dir, |_| {}, index).map_err(|error| error.to_string())
}

fn mode(value: &str) -> Result<ContextMode, String> {
    match value {
        "follow-cursor" => Ok(ContextMode::FollowCursor),
        "whole-note" => Ok(ContextMode::WholeNote),
        "selection" => Ok(ContextMode::Selection),
        other => Err(format!(
            "unknown mode {other:?}: use follow-cursor, whole-note, or selection"
        )),
    }
}

fn snippet(hit: &LibraryHit) -> String {
    hit.snippet
        .iter()
        .map(|part| {
            if part.hit {
                format!("[{}]", part.text)
            } else {
                part.text.clone()
            }
        })
        .collect()
}

fn print_hit(hit: &LibraryHit) {
    println!(
        "{}  ({})  ref:{}/{}",
        hit.title, hit.work_name, hit.work_id, hit.article_id
    );
    let text = snippet(hit);
    if !text.is_empty() {
        println!("    {text}");
    }
}

fn emit(value: &impl serde::Serialize) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string(value).map_err(|error| error.to_string())?
    );
    Ok(())
}

pub(crate) fn run(command: RefCommand, json: bool) -> Result<(), String> {
    match command {
        RefCommand::Add {
            source,
            data_dir,
            light,
            timeout,
        } => {
            let library = open(&data_dir, true)?;
            let work = library
                .add_work(&AddWorkRequest {
                    source_path: source.to_string_lossy().into_owned(),
                    light,
                    vault_key: None,
                })
                .map_err(|error| error.to_string())?;
            let finished = library.wait_idle(Duration::from_secs(timeout));
            let works = library.list(None).map_err(|error| error.to_string())?;
            let work = works
                .into_iter()
                .find(|item| item.id == work.id)
                .unwrap_or(work);
            if json {
                emit(&serde_json::json!({"work": work, "finished": finished}))?;
            } else {
                println!(
                    "{} ({}): {:?}, {} articles",
                    work.name, work.id, work.status, work.article_count
                );
                if !finished {
                    eprintln!(
                        "indexing did not finish in time; it resumes the next time the library opens"
                    );
                }
            }
            Ok(())
        }
        RefCommand::Works { data_dir } => {
            let works = open(&data_dir, false)?
                .list(None)
                .map_err(|error| error.to_string())?;
            if json {
                return emit(&works);
            }
            for work in works {
                println!(
                    "{}\t{:?}\t{} articles\t{}",
                    work.id, work.status, work.article_count, work.name
                );
            }
            Ok(())
        }
        RefCommand::Search {
            query,
            data_dir,
            works,
            category,
            limit,
        } => {
            let result = open(&data_dir, false)?
                .search(&SearchRequest {
                    query,
                    vault_key: None,
                    works,
                    category,
                    limit: Some(limit),
                })
                .map_err(|error| error.to_string())?;
            if json {
                return emit(&result);
            }
            result.hits.iter().for_each(print_hit);
            if !result.indexing.is_empty() {
                eprintln!("still indexing: {}", result.indexing.join(", "));
            }
            Ok(())
        }
        RefCommand::Suggest {
            vault,
            note,
            data_dir,
            mode: mode_name,
            line,
            limit,
        } => {
            let vault_root = vault
                .canonicalize()
                .map_err(|_| "the vault folder is unavailable".to_string())?;
            let path = vault_root.join(&note);
            if !path.starts_with(&vault_root) || note.split(['/', '\\']).any(|part| part == "..") {
                return Err("the note must be inside the vault".into());
            }
            let bytes = std::fs::read(&path).map_err(|error| format!("{note}: {error}"))?;
            let text = String::from_utf8_lossy(&bytes);
            let inside = std::path::absolute(&data_dir)
                .ok()
                .and_then(|dir| {
                    dir.ancestors()
                        .find_map(|folder| folder.canonicalize().ok())
                })
                .is_some_and(|dir| dir.starts_with(&vault_root));
            if inside {
                return Err("the data folder cannot live inside a vault".into());
            }
            let library = open(&data_dir, false)?;
            library
                .check_outside(&vault_root)
                .map_err(|error| error.to_string())?;
            let suggestions = library
                .suggest(&SuggestRequest {
                    revision: 0,
                    vault_key: None,
                    note_key: Some(note.clone()),
                    context: note_context(&note, &text, mode(&mode_name)?, line, None),
                    limit: Some(limit),
                })
                .map_err(|error| error.to_string())?;
            if json {
                return emit(&suggestions);
            }
            for group in &suggestions.groups {
                println!("{}  {:?}", group.title, group.reasons);
                for hit in &group.variants {
                    print!("  ");
                    print_hit(hit);
                }
            }
            Ok(())
        }
    }
}
