//! Ranking regression (spec section 12): suggestions for labeled notes over a synthetic
//! corpus must keep finding the articles each note names, aliases, or describes.
//! Thresholds sit just under the synthetic baseline measured by `examples/l0_harness.rs`
//! (docs/spikes/w8-l0-ranking.md); a real labeled set replaces them after L0.

mod support {
    pub mod measure;
    pub mod synthetic;
}

use std::time::Duration;

use notes_library::{AddWorkRequest, Library};
use support::{measure, synthetic};

#[test]
fn labeled_notes_find_their_articles() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("work");
    let corpus = synthetic::write_corpus(&source, 400, 20, 7);
    let library = Library::open(&temp.path().join("data"), |_| {}).unwrap();
    library
        .add_work(&AddWorkRequest {
            source_path: source.display().to_string(),
            light: false,
            vault_key: None,
        })
        .unwrap();
    assert!(library.wait_idle(Duration::from_secs(120)));
    assert_eq!(corpus.articles.len(), 400);

    let quality = measure::quality(&library, &corpus.notes);
    eprintln!(
        "synthetic P@5 {:.3}, R@5 {:.3}",
        quality.precision, quality.recall
    );
    assert!(quality.recall >= RECALL_FLOOR, "R@5 {:.3}", quality.recall);
    assert!(
        quality.precision >= PRECISION_FLOOR,
        "P@5 {:.3}",
        quality.precision
    );
}

const RECALL_FLOOR: f64 = 0.9;
// Three articles are relevant per note, so 0.6 is the most P@5 can be.
const PRECISION_FLOOR: f64 = 0.55;
