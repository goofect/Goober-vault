//! Stage 0 characterization tests (docs/implementation-roadmap.md §3). They pin down how
//! the core behaves today, so later stages can change it knowingly:
//! - parallel indexing matches sequential parsing for blocks, links, and tags;
//! - concurrent submitters and readers run while every runtime index pass is published by
//!   the one named writer thread, and every save lands.

use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use notes_core::index::Index;
use notes_core::{LinkKind, SaveOutcome, Vault, VaultEvent, VaultSession, analyze};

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
    let mut tags_by_note = BTreeSet::new();
    let mut blocks = BTreeSet::new();
    for i in 0..200 {
        let path = format!("f{}/n{i}.md", i % 5);
        let a = analyze(&fs::read_to_string(vault_dir.path().join(&path)).unwrap());
        for block in &a.blocks {
            blocks.insert((
                path.clone(),
                block.kind.to_string(),
                block.line_start,
                block.anchor.clone(),
                block.heading_path.clone(),
            ));
        }
        for l in a.links {
            links.insert((path.clone(), l.target, kind(l.kind), l.line));
        }
        for t in a.tags {
            let tag = t.name.to_lowercase();
            tags.insert(tag.clone());
            tags_by_note.insert((path.clone(), tag));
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

    let mut indexed_tags_by_note = BTreeSet::new();
    for tag in &tags {
        for path in reader.notes_with_tag(tag).unwrap() {
            indexed_tags_by_note.insert((path, tag.clone()));
        }
    }
    assert_eq!(tags_by_note, indexed_tags_by_note);

    let mut indexed_blocks = BTreeSet::new();
    for i in 0..200 {
        let path = format!("f{}/n{i}.md", i % 5);
        for block in reader.blocks(&path).unwrap().blocks {
            indexed_blocks.insert((
                path.clone(),
                block.kind,
                block.line,
                block.authored_anchor,
                block.heading_path,
            ));
        }
    }
    assert_eq!(blocks, indexed_blocks);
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
    let (writer_events, writer_event_rx) = std::sync::mpsc::channel();
    let session = Arc::new(
        VaultSession::open(vault_dir.path(), index_dir.path(), move |events| {
            if let Some(full) = events.iter().find_map(|event| match event {
                VaultEvent::IndexUpdated { full, .. } => Some(*full),
                _ => None,
            }) {
                let current = std::thread::current();
                let _ = writer_events.send((current.id(), current.name().map(str::to_owned), full));
            }
        })
        .unwrap(),
    );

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

    // A forced final pass yields an IndexUpdated event only after its transaction has
    // committed. Every observed runtime write pass must come from the same worker.
    session.rebuild_index();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut writer_threads = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "the final index rebuild did not publish"
        );
        let (thread_id, thread_name, full) = writer_event_rx
            .recv_timeout(remaining)
            .expect("an index write pass should be published");
        if !writer_threads
            .iter()
            .any(|(seen_id, _): &(std::thread::ThreadId, Option<String>)| seen_id == &thread_id)
        {
            writer_threads.push((thread_id, thread_name));
        }
        if full {
            break;
        }
    }
    assert_eq!(
        writer_threads.len(),
        1,
        "index passes used multiple threads"
    );
    assert_eq!(writer_threads[0].1.as_deref(), Some("index-writer"));
}
