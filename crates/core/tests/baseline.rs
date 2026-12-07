//! Stage 0 characterization tests (docs/implementation-roadmap.md §3). They pin down how
//! the core behaves today, so later stages can change it knowingly:
//! - parsing in parallel indexes exactly what parsing one note at a time would;
//! - one writer thread takes saves from many threads at once, and readers keep working
//!   while it writes; every save lands.

use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use notes_core::index::Index;
use notes_core::{LinkKind, SaveOutcome, Vault, VaultSession, analyze};

fn note(i: usize) -> String {
    let tag = ["alpha", "beta", "gamma/deep"][i % 3];
    format!(
        "# Note {i}\n\nLinks to [[n{}]] and ![[n{}#Note {}]] and [md](n{}.md). #{tag}\n\n- item ^b{i}\n",
        (i + 1) % 200,
        (i + 7) % 200,
        (i + 7) % 200,
        (i + 3) % 200,
    )
}

#[test]
fn parallel_indexing_matches_parsing_one_note_at_a_time() {
    // More notes than one chunk times the threads, in folders, so the parallel reader
    // splits the work several ways.
    let vault_dir = tempfile::tempdir().unwrap();
    for i in 0..200 {
        let dir = vault_dir.path().join(format!("f{}", i % 5));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("n{i}.md")), note(i)).unwrap();
    }
    let vault = Vault::open(vault_dir.path()).unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("v.sqlite")).unwrap();
    index.rebuild(&vault).unwrap();
    let reader = index.reader().unwrap();

    // The same facts, parsed one note at a time on this thread.
    let mut links = BTreeSet::new();
    let mut tags = BTreeSet::new();
    for i in 0..200 {
        let path = format!("f{}/n{i}.md", i % 5);
        let a = analyze(&fs::read_to_string(vault_dir.path().join(&path)).unwrap());
        for l in a.links {
            links.insert((path.clone(), l.target, kind(l.kind), l.line));
        }
        for t in a.tags {
            tags.insert(t.name.to_lowercase());
        }
    }

    let indexed: BTreeSet<_> = reader
        .links()
        .unwrap()
        .into_iter()
        .map(|(p, t, k, line)| (p, t, kind(k), line))
        .collect();
    assert_eq!(indexed.len(), 200 * 3);
    assert_eq!(indexed, links);
    let indexed_tags: BTreeSet<_> = reader
        .tags()
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_lowercase())
        .collect();
    assert_eq!(tags, indexed_tags);
}

fn kind(k: LinkKind) -> &'static str {
    match k {
        LinkKind::Wikilink => "wiki",
        LinkKind::Embed => "embed",
        LinkKind::Markdown => "markdown",
    }
}

#[test]
fn one_writer_takes_saves_from_many_threads_while_readers_search() {
    let vault_dir = tempfile::tempdir().unwrap();
    for i in 0..8 {
        fs::write(
            vault_dir.path().join(format!("w{i}.md")),
            format!("# w{i}\nstart"),
        )
        .unwrap();
    }
    let index_dir = tempfile::tempdir().unwrap();
    let session = Arc::new(VaultSession::open(vault_dir.path(), index_dir.path(), |_| {}).unwrap());

    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let s = session.clone();
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut searches = 0;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    s.search("start", 20)
                        .expect("a search failed while saves were indexed");
                    searches += 1;
                }
                searches
            })
        })
        .collect();

    let writers: Vec<_> = (0..8)
        .map(|i| {
            let s = session.clone();
            std::thread::spawn(move || {
                let path = format!("w{i}.md");
                for round in 0..5 {
                    let base = s.vault().read_note(&path).unwrap().revision;
                    // A word only the last save has, so finding it proves the index
                    // caught up with that save, not an earlier one.
                    let last = if round == 4 {
                        format!(" final{i}token")
                    } else {
                        String::new()
                    };
                    let text = format!("# w{i}\nround{round} writer{i}marker{last}");
                    match s.save_note(&path, &text, &base).unwrap() {
                        SaveOutcome::Saved { .. } => {}
                        SaveOutcome::Conflict { .. } => panic!("{path} conflicted with itself"),
                    }
                }
            })
        })
        .collect();
    for w in writers {
        w.join().unwrap();
    }

    // Every last save reaches the index (snippets come from the file, so only the hit's
    // presence for the last-save word says anything about the index).
    let deadline = Instant::now() + Duration::from_secs(30);
    for i in 0..8 {
        let word = format!("final{i}token");
        loop {
            let hits = session.search(&word, 5).unwrap();
            if hits.iter().any(|h| h.path == format!("w{i}.md")) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the last save of w{i}.md never reached the index"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            fs::read_to_string(vault_dir.path().join(format!("w{i}.md"))).unwrap(),
            format!("# w{i}\nround4 writer{i}marker final{i}token")
        );
    }

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for r in readers {
        assert!(r.join().unwrap() > 0);
    }
}
