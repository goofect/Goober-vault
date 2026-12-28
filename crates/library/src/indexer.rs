//! Store layer: the background indexer. One thread, one work at a time, so every work
//! has a single writer. Each batch is its own transaction and records how far it got,
//! so a pause, a quit or a crash resumes where it stopped.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::registry::{WorkCounts, WorkStatus};
use crate::store::{PASS_LEADS, PASS_LINKS, PASS_TEXT, PASS_TITLES, WorkIndex};
use crate::{LibraryEvent, Shared};

/// Entries or articles per transaction.
pub(crate) const BATCH: usize = 128;

#[derive(Default)]
pub(crate) struct Control {
    pub queue: VecDeque<String>,
    pub paused: HashSet<String>,
    pub cancelled: HashSet<String>,
    /// Asked for again while it was running: run once more with what has changed since.
    pub rerun: HashSet<String>,
    pub running: Option<String>,
    pub shutdown: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    Paused,
    Cancelled,
    Shutdown,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Finished,
    Stopped(Stop),
}

pub(crate) fn run(shared: Arc<Shared>) {
    loop {
        let id = {
            let mut control = shared.control.lock().unwrap();
            loop {
                if control.shutdown {
                    return;
                }
                if let Some(id) = control.queue.pop_front() {
                    if control.paused.contains(&id) || control.cancelled.contains(&id) {
                        continue;
                    }
                    control.running = Some(id.clone());
                    break id;
                }
                control = shared.changed.wait(control).unwrap();
            }
        };
        let outcome = index_work(&shared, &id);
        let again = shared.control.lock().unwrap().rerun.remove(&id);
        let (status, error) = match &outcome {
            _ if again && !matches!(outcome, Ok(Outcome::Stopped(Stop::Cancelled))) => {
                (Some(WorkStatus::Queued), None)
            }
            Ok(Outcome::Finished) => (Some(WorkStatus::Ready), None),
            Ok(Outcome::Stopped(Stop::Paused)) => (Some(WorkStatus::Paused), None),
            // Picked up again at the next open.
            Ok(Outcome::Stopped(Stop::Shutdown)) => (Some(WorkStatus::Queued), None),
            Ok(Outcome::Stopped(Stop::Cancelled)) => (None, None),
            Err(Error::WorkUnavailable(_)) => (Some(WorkStatus::Unavailable), None),
            Err(error) => (Some(WorkStatus::Failed), Some(error.to_string())),
        };
        if let Some(status) = status {
            let _ = shared
                .registry
                .lock()
                .unwrap()
                .set_status(&id, status, error.as_deref());
            shared.sink.publish(LibraryEvent::WorkChanged {
                work_id: id.clone(),
                status,
            });
        }
        {
            let mut control = shared.control.lock().unwrap();
            control.running = None;
            if again && !control.cancelled.contains(&id) {
                control.queue.push_back(id.clone());
            }
        }
        shared.changed.notify_all();
    }
}

fn should_stop(shared: &Shared, id: &str) -> Option<Stop> {
    let control = shared.control.lock().unwrap();
    if control.shutdown {
        Some(Stop::Shutdown)
    } else if control.cancelled.contains(id) {
        Some(Stop::Cancelled)
    } else if control.paused.contains(id) {
        Some(Stop::Paused)
    } else {
        None
    }
}

fn database_bytes(path: &Path) -> u64 {
    ["", "-wal"]
        .iter()
        .filter_map(|suffix| std::fs::metadata(format!("{}{suffix}", path.display())).ok())
        .map(|metadata| metadata.len())
        .sum()
}

struct Run<'a> {
    shared: &'a Shared,
    id: &'a str,
    index: WorkIndex,
    index_path: std::path::PathBuf,
    skipped: u64,
}

impl Run<'_> {
    fn report(&self, passes_done: u8) -> Result<()> {
        let counts = WorkCounts {
            passes_done,
            article_count: self.index.article_count()?,
            index_bytes: database_bytes(&self.index_path),
            skipped_entries: self.skipped,
        };
        self.index
            .set_meta("passes_done", &passes_done.to_string())?;
        self.index.set_meta("skipped", &self.skipped.to_string())?;
        self.shared
            .registry
            .lock()
            .unwrap()
            .set_counts(self.id, &counts)?;
        self.shared.sink.publish(LibraryEvent::WorkChanged {
            work_id: self.id.to_string(),
            status: WorkStatus::Indexing,
        });
        Ok(())
    }

    fn progress(&self, pass: u8, done: u64, total: u64) {
        self.shared.sink.publish(LibraryEvent::Progress {
            work_id: self.id.to_string(),
            pass,
            done,
            total,
        });
    }
}

/// Runs every pass that is not done for one work.
pub(crate) fn index_work(shared: &Shared, id: &str) -> Result<Outcome> {
    let work = shared
        .registry
        .lock()
        .unwrap()
        .work(id, None)?
        .ok_or_else(|| Error::UnknownWork(id.to_string()))?;
    let mut source = crate::source::open(Path::new(&work.source_path))?;
    shared
        .registry
        .lock()
        .unwrap()
        .set_status(id, WorkStatus::Indexing, None)?;
    shared.sink.publish(LibraryEvent::WorkChanged {
        work_id: id.to_string(),
        status: WorkStatus::Indexing,
    });

    let index_path = shared.root.join(id).join("index.sqlite");
    let mut index = WorkIndex::open_writer(&index_path)?;
    // Switching between the full and the lighter mode rebuilds the index.
    let light = if work.light { "1" } else { "0" };
    if index.meta("light")?.is_some_and(|stored| stored != light) {
        drop(index);
        crate::store::remove_database(&index_path)?;
        index = WorkIndex::open_writer(&index_path)?;
    }
    index.set_meta("light", light)?;
    let skipped = index
        .meta("skipped")?
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let mut run = Run {
        shared,
        id,
        index,
        index_path,
        skipped,
    };

    let source_hash = source.source_hash()?;
    let passes_done: u8 = run
        .index
        .meta("passes_done")?
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    if run.index.meta("source_hash")?.as_deref() == Some(source_hash.as_str())
        && passes_done >= PASS_LINKS
    {
        run.report(PASS_LINKS)?;
        return Ok(Outcome::Finished);
    }

    // Pass 1: titles, aliases and redirects, for new and changed entries.
    let entries = source.entries(true)?;
    let stored = run.index.stored_entries()?;
    let current: HashSet<&str> = entries.iter().map(|entry| entry.key.as_str()).collect();
    let removed: Vec<&String> = stored
        .keys()
        .filter(|key| !current.contains(key.as_str()))
        .collect();
    let pending: Vec<_> = entries
        .iter()
        .filter(|entry| stored.get(&entry.key) != Some(&entry.hash))
        .collect();
    let changed = !removed.is_empty() || !pending.is_empty();
    {
        let transaction = run.index.begin()?;
        for key in removed {
            run.index.remove_entry(key)?;
        }
        transaction.commit()?;
    }
    let total = pending.len() as u64;
    for (batch_number, batch) in pending.chunks(BATCH).enumerate() {
        if let Some(stop) = should_stop(shared, id) {
            run.report(0)?;
            return Ok(Outcome::Stopped(stop));
        }
        let transaction = run.index.begin()?;
        for entry in batch {
            run.index.remove_entry(&entry.key)?;
            match source.read_article(&entry.key) {
                Ok(article) => match &article.redirect_to {
                    Some(target) => {
                        run.index.insert_entry(&entry.key, &entry.hash)?;
                        run.index.insert_redirect(
                            &entry.key,
                            &article.article_id,
                            &article.title,
                            target,
                        )?;
                    }
                    None => {
                        run.index.insert_entry(&entry.key, &entry.hash)?;
                        if !run.index.insert_article(&entry.key, &article)? {
                            run.skipped += 1;
                        }
                    }
                },
                Err(Error::WorkUnavailable(path)) => return Err(Error::WorkUnavailable(path)),
                Err(_) => {
                    // Recorded so it is not retried until it changes.
                    run.index.insert_entry(&entry.key, &entry.hash)?;
                    run.skipped += 1;
                }
            }
        }
        transaction.commit()?;
        run.progress(
            PASS_TITLES,
            ((batch_number + 1) * BATCH).min(pending.len()) as u64,
            total,
        );
    }
    if changed {
        run.index.apply_redirects()?;
    }
    run.report(PASS_TITLES)?;

    // Passes 2 to 4 read each waiting article again and store one more layer.
    let light_mode = work.light;
    for pass in [PASS_LEADS, PASS_TEXT, PASS_LINKS] {
        let total = run.index.count_waiting(pass)?;
        let mut done = 0;
        loop {
            if let Some(stop) = should_stop(shared, id) {
                run.report(pass - 1)?;
                return Ok(Outcome::Stopped(stop));
            }
            let batch = run.index.waiting(pass, BATCH)?;
            if batch.is_empty() {
                break;
            }
            let transaction = run.index.begin()?;
            let mut cache: HashMap<String, crate::source::ImportedArticle> = HashMap::new();
            for (rowid, key) in &batch {
                let article = match cache.get(key) {
                    Some(article) => article.clone(),
                    None => match source.read_article(key) {
                        Ok(article) => {
                            cache.insert(key.clone(), article.clone());
                            article
                        }
                        Err(Error::WorkUnavailable(path)) => {
                            return Err(Error::WorkUnavailable(path));
                        }
                        // An entry that cannot be read now keeps its title and moves on.
                        Err(_) => crate::source::ImportedArticle::default(),
                    },
                };
                match pass {
                    PASS_LEADS => run.index.store_lead(*rowid, &article)?,
                    PASS_TEXT => run
                        .index
                        .store_text(*rowid, (!light_mode).then_some(article.body_text.as_str()))?,
                    _ => run.index.store_links(*rowid, &article)?,
                }
            }
            transaction.commit()?;
            done += batch.len() as u64;
            run.progress(pass, done, total);
        }
        if pass == PASS_LINKS && (changed || total > 0) {
            run.index.rebuild_links()?;
        }
        run.report(pass)?;
    }
    run.index.set_meta("source_hash", &source_hash)?;
    run.report(PASS_LINKS)?;
    Ok(Outcome::Finished)
}
