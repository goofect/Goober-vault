use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

struct Fixture {
    vault: tempfile::TempDir,
    _data: tempfile::TempDir,
    session: Arc<VaultSession>,
}

fn open(files: &[(&str, &str)]) -> Fixture {
    let vault = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    for (path, text) in files {
        std::fs::write(vault.path().join(path), text).unwrap();
    }
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        ..Default::default()
    };
    let session = Arc::new(VaultSession::open_with(vault.path(), &storage, |_| {}).unwrap());
    session.wait_for_index_barrier().unwrap();
    Fixture {
        vault,
        _data: data,
        session,
    }
}

/// Holds the index writer inside its next pass until the returned sender is used.
fn hold_index(session: &VaultSession) -> mpsc::Sender<()> {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    *session.shared.index_pass_gate.lock().unwrap() = Some((entered_tx, release_rx));
    session.enqueue(Job::Reconcile);
    entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    release_tx
}

fn rename_on_a_thread(session: &Arc<VaultSession>) -> std::thread::JoinHandle<RenameReport> {
    let session = Arc::clone(session);
    std::thread::spawn(move || session.rename("Entry.md", "Alpha.md").unwrap())
}

/// Returns once the rename has asked for the index barrier, or has finished without one.
fn wait_for_barrier_request<T>(
    session: &VaultSession,
    before: usize,
    renaming: &std::thread::JoinHandle<T>,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while session.shared.index_barrier_requests.load(Ordering::SeqCst) == before
        && !renaming.is_finished()
    {
        assert!(Instant::now() < deadline, "the rename never started");
        std::thread::yield_now();
    }
}

#[test]
fn a_rename_right_after_a_save_rewrites_the_saved_link() {
    let f = open(&[("Entry.md", "body\n"), ("ref.md", "no link yet\n")]);
    let release = hold_index(&f.session);
    let base = f.session.read_note_source("ref.md").unwrap().revision;
    f.session
        .save_note("ref.md", "see [[Entry]]\n", &base)
        .unwrap();

    let before = f
        .session
        .shared
        .index_barrier_requests
        .load(Ordering::SeqCst);
    let renaming = rename_on_a_thread(&f.session);
    wait_for_barrier_request(&f.session, before, &renaming);
    release.send(()).unwrap();
    let report = renaming.join().unwrap();

    assert_eq!(report.rewritten, ["ref.md"]);
    assert!(report.skipped.is_empty());
    assert_eq!(
        std::fs::read_to_string(f.vault.path().join("ref.md")).unwrap(),
        "see [[Alpha]]\n"
    );
}

#[test]
fn a_rename_rewrites_a_link_saved_while_it_waited_for_the_index() {
    let f = open(&[("Entry.md", "body\n"), ("ref.md", "no link yet\n")]);
    let release = hold_index(&f.session);
    let before = f
        .session
        .shared
        .index_barrier_requests
        .load(Ordering::SeqCst);
    let renaming = rename_on_a_thread(&f.session);
    wait_for_barrier_request(&f.session, before, &renaming);
    // Let the barrier be queued, then take the save lock ahead of the rename.
    std::thread::sleep(Duration::from_millis(200));
    let save = f.session.shared.save_lock.lock().unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    f.session.jobs.send(Job::Barrier(done_tx)).unwrap();
    release.send(()).unwrap();
    done_rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .unwrap();

    // What `save_note` does under the lock, after the rename's barrier has passed.
    let text = "see [[Entry]]\n";
    let shared = &f.session.shared;
    shared.pending_saves.lock().unwrap().insert(
        "ref.md".into(),
        blake3::hash(text.as_bytes()).to_hex().to_string(),
    );
    shared.touched.lock().unwrap().insert("ref.md".into());
    std::fs::write(f.vault.path().join("ref.md"), text).unwrap();
    f.session.enqueue(Job::Saved);
    drop(save);

    assert_eq!(renaming.join().unwrap().rewritten, ["ref.md"]);
    assert_eq!(
        std::fs::read_to_string(f.vault.path().join("ref.md")).unwrap(),
        "see [[Alpha]]\n"
    );
}
