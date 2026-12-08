//! Speed budgets on a synthetic vault (3,000 notes, measured on an M-series Mac in release:
//! open 0.3 s, reopen 0.13 s, search 1 ms, backlinks 26 ms, save to indexed 0.17 s, of
//! which 0.12 s is the coalescing wait). Budgets are about three times that. Timings are printed always and enforced only in
//! release builds (`cargo test --release -p notes-core --test budgets -- --nocapture`),
//! since debug builds are many times slower. Work counts are enforced always.
//!
//! Set NOTES_BUDGET_NOTES to try another size.

use std::fs;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notes_core::VaultSession;

fn note(i: usize, n: usize) -> String {
    let mut s = format!(
        "---\ntags: [area/{}]\nfield_state: open\n---\n# Note {i}\n\n",
        i % 20
    );
    for p in 0..8 {
        s.push_str(&format!(
            "Paragraph {p} about topic{} with [[n{}]] and #tag{} and some ordinary words to index. ^b{p}\n\n",
            i % 50,
            (i * 7 + p) % n,
            p
        ));
    }
    s.push_str("## Details\n\n- [ ] a task\n- item with $x^2$\n");
    s
}

fn check(name: &str, took: Duration, budget_ms: u64) {
    eprintln!(
        "{name}: {:.1} ms (budget {budget_ms} ms in release)",
        took.as_secs_f64() * 1000.0
    );
    if !cfg!(debug_assertions) {
        assert!(
            took <= Duration::from_millis(budget_ms),
            "{name} took {took:?}"
        );
    }
}

#[test]
fn synthetic_vault_budgets() {
    let n: usize = std::env::var("NOTES_BUDGET_NOTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    let vault = tempfile::tempdir().unwrap();
    for i in 0..n {
        let dir = vault.path().join(format!("f{}", i % 30));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("n{i}.md")), note(i, n)).unwrap();
    }
    let index = tempfile::tempdir().unwrap();

    let started = Instant::now();
    let (tx, rx) = mpsc::channel();
    let s = VaultSession::open(vault.path(), index.path(), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    check(&format!("first open, {n} notes"), started.elapsed(), 1000);
    assert_eq!(s.opened.added.len(), n);
    drop(s);

    let started = Instant::now();
    let (tx, rx2) = mpsc::channel();
    let s = VaultSession::open(vault.path(), index.path(), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    check("reopen with an up-to-date index", started.elapsed(), 500);
    assert!(s.opened.is_empty());
    drop(rx);

    let started = Instant::now();
    let hits = s.search("topic7 ordinary", 50).unwrap();
    check("search", started.elapsed(), 20);
    assert!(!hits.is_empty());

    let started = Instant::now();
    let _ = s.backlinks("f0/n0.md").unwrap();
    check("backlinks", started.elapsed(), 100);

    let started = Instant::now();
    assert!(!s.suggest_links("n12", 20).unwrap().is_empty());
    check("link suggestions", started.elapsed(), 10);

    let started = Instant::now();
    assert!(!s.notes_with_tag("area").unwrap().is_empty());
    check("notes with tag", started.elapsed(), 20);

    let path = "f1/n1.md";
    let base = s.vault().read_note(path).unwrap().revision;
    let started = Instant::now();
    s.save_note(path, "# edited\nnew words", &base).unwrap();
    rx2.recv_timeout(Duration::from_secs(30)).unwrap();
    check(
        "save, then the pass that indexes it",
        started.elapsed(),
        600,
    );
    assert!(
        s.search("edited", 10)
            .unwrap()
            .iter()
            .any(|h| h.path == path)
    );
}
