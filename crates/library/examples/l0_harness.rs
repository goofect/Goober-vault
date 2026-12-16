//! W8 L0 measurement harness: index a work, then measure suggestion quality on labeled
//! notes, index size and index time, for full and light indexing.
//!
//! Synthetic (the default): `cargo run --release -p notes-library --example l0_harness`
//! Real work: `... --example l0_harness -- <source> <labels.json>` where labels.json is
//! `[{"note": "/path/to/note.md", "relevant": ["article-id", ...]}, ...]`.
//! Results go to stdout as a Markdown table. Never point it at a real vault folder:
//! notes are read, and nothing is written outside a temporary directory.

#[path = "../tests/support/measure.rs"]
mod measure;
#[path = "../tests/support/synthetic.rs"]
mod synthetic;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use notes_library::{AddWorkRequest, Library};
use synthetic::LabeledNote;

fn dir_bytes(path: &Path) -> u64 {
    walkdir::WalkDir::new(path)
        .into_iter()
        .filter_map(Result::ok)
        .filter_map(|entry| entry.metadata().ok())
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
        .sum()
}

struct Run {
    label: String,
    articles: u64,
    seconds: f64,
    index_bytes: u64,
    quality: measure::Quality,
    by_kind: Option<[f64; 3]>,
}

fn run(label: &str, source: &Path, notes: &[LabeledNote], light: bool, kinds: bool) -> Run {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let library = Library::open(&data, |_| {}).unwrap();
    let started = Instant::now();
    let work = library
        .add_work(&AddWorkRequest {
            source_path: source.display().to_string(),
            light,
            vault_key: None,
        })
        .unwrap();
    assert!(
        library.wait_idle(Duration::from_secs(6 * 3600)),
        "indexing did not finish"
    );
    let seconds = started.elapsed().as_secs_f64();
    eprintln!("{label}: indexed in {seconds:.2}s");
    let info = library
        .list(None)
        .unwrap()
        .into_iter()
        .find(|item| item.id == work.id)
        .unwrap();
    let asked = Instant::now();
    let quality = measure::quality(&library, notes);
    eprintln!(
        "{label}: {} suggestions in {:.2}s",
        notes.len(),
        asked.elapsed().as_secs_f64()
    );
    // Per kind: the synthetic notes list the named, aliased, then described article.
    let by_kind = kinds.then(|| {
        let mut found = [0.0; 3];
        for note in notes {
            let top = measure::top(&library, note, measure::AT);
            for (kind, id) in note.relevant.iter().enumerate().take(3) {
                if top.contains(id) {
                    found[kind] += 1.0 / notes.len() as f64;
                }
            }
        }
        found
    });
    Run {
        label: label.to_string(),
        articles: info.article_count,
        seconds,
        index_bytes: dir_bytes(&data.join("library")),
        quality,
        by_kind,
    }
}

fn load_labels(path: &Path) -> Vec<LabeledNote> {
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    value
        .as_array()
        .expect("labels.json is an array")
        .iter()
        .map(|item| {
            let note = PathBuf::from(item["note"].as_str().expect("note path"));
            LabeledNote {
                path: note.file_name().unwrap().to_string_lossy().into_owned(),
                text: std::fs::read_to_string(&note).unwrap(),
                relevant: item["relevant"]
                    .as_array()
                    .expect("relevant ids")
                    .iter()
                    .map(|id| id.as_str().unwrap().to_string())
                    .collect(),
            }
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut runs = Vec::new();
    let mut source_bytes = Vec::new();
    if let [source, labels] = args.as_slice() {
        let source = PathBuf::from(source);
        let notes = load_labels(Path::new(labels));
        source_bytes.push(dir_bytes(&source));
        runs.push(run("full", &source, &notes, false, false));
        runs.push(run("light", &source, &notes, true, false));
    } else {
        let sizes: Vec<usize> = std::env::var("L0_SIZES")
            .unwrap_or_else(|_| "1000,10000".into())
            .split(',')
            .map(|size| {
                size.trim()
                    .parse()
                    .expect("L0_SIZES is a list of article counts")
            })
            .collect();
        for size in sizes {
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("work");
            let corpus = synthetic::write_corpus(&source, size, 20, 7);
            source_bytes.push(dir_bytes(&source));
            runs.push(run(
                &format!("synthetic {size} full"),
                &source,
                &corpus.notes,
                false,
                true,
            ));
            runs.push(run(
                &format!("synthetic {size} light"),
                &source,
                &corpus.notes,
                true,
                true,
            ));
        }
    }
    println!(
        "| Run | Articles | Index time (s) | Index size | Bytes per article | P@5 | R@5 | Named | Aliased | Described |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for run in &runs {
        let kinds = run
            .by_kind
            .map(|[a, b, c]| format!("{a:.2} | {b:.2} | {c:.2}"))
            .unwrap_or_else(|| "- | - | -".into());
        println!(
            "| {} | {} | {:.2} | {:.1} MB | {} | {:.3} | {:.3} | {kinds} |",
            run.label,
            run.articles,
            run.seconds,
            run.index_bytes as f64 / 1e6,
            run.index_bytes / run.articles.max(1),
            run.quality.precision,
            run.quality.recall,
        );
    }
    println!();
    for bytes in source_bytes {
        println!("Source size: {:.1} MB", bytes as f64 / 1e6);
    }
}
