use super::*;
use std::fs;

struct Fixture {
    vault: tempfile::TempDir,
    data: tempfile::TempDir,
    session: VaultSession,
}

const NOTE: &str = "# Entry\n\n## Alpha\n\nfirst\n\n## Beta\n\nsecond\n";

fn open() -> Fixture {
    let vault = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    for folder in ["group", "topic/inner"] {
        fs::create_dir_all(vault.path().join(folder)).unwrap();
    }
    fs::write(vault.path().join("group/Entry.md"), NOTE).unwrap();
    let session = VaultSession::open(vault.path(), data.path(), |_| {}).unwrap();
    session.wait_for_index_barrier().unwrap();
    Fixture {
        vault,
        data,
        session,
    }
}

fn heading(session: &VaultSession, path: &str, heading_path: &str) -> String {
    session
        .note_headings(path)
        .unwrap()
        .into_iter()
        .find(|heading| heading.heading_path == heading_path)
        .unwrap()
        .block_id
}

fn listed(session: &VaultSession, note: &str, folder: &str) -> Option<Vec<NotePage>> {
    session
        .note_folders()
        .unwrap()
        .notes
        .get(note)
        .and_then(|folders| folders.get(folder))
        .cloned()
}

#[test]
fn a_note_is_listed_in_other_folders_without_a_change_to_any_file() {
    let fixture = open();
    let session = &fixture.session;
    let beta = heading(session, "group/Entry.md", "Entry#Beta");

    session
        .set_note_folder("group/Entry.md", "topic", Some(&[beta]))
        .unwrap();
    session
        .set_note_folder("group/Entry.md", "", Some(&[]))
        .unwrap();

    let pages = listed(session, "group/Entry.md", "topic").unwrap();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].heading, "Entry#Beta");
    // The stored ID is not a handle, and is the one the heading now has.
    assert_eq!(pages[0].block_id, heading(session, "group/Entry.md", "Entry#Beta"));
    assert_eq!(listed(session, "group/Entry.md", "").unwrap(), []);
    assert_eq!(
        fs::read_to_string(fixture.vault.path().join("group/Entry.md")).unwrap(),
        NOTE
    );
    assert!(!fixture.vault.path().join("topic/Entry.md").exists());

    session
        .set_note_folder("group/Entry.md", "topic", None)
        .unwrap();
    assert_eq!(listed(session, "group/Entry.md", "topic"), None);
    assert!(listed(session, "group/Entry.md", "").is_some());
}

#[test]
fn a_page_follows_its_heading_through_an_edit_above_it() {
    let fixture = open();
    let session = &fixture.session;
    let beta = heading(session, "group/Entry.md", "Entry#Beta");
    session
        .set_note_folder("group/Entry.md", "topic", Some(&[beta]))
        .unwrap();
    let stored = listed(session, "group/Entry.md", "topic").unwrap()[0]
        .block_id
        .clone();

    let read = session.read_note_source("group/Entry.md").unwrap();
    let text = NOTE.replace("# Entry\n", "# Entry\n\nabove\n");
    session
        .save_note("group/Entry.md", &text, &read.revision)
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    assert_eq!(heading(session, "group/Entry.md", "Entry#Beta"), stored);
}

#[test]
fn a_folder_list_follows_a_renamed_note_and_a_renamed_folder() {
    let fixture = open();
    let session = &fixture.session;
    session
        .set_note_folder("group/Entry.md", "topic/inner", Some(&[]))
        .unwrap();

    session.rename("group/Entry.md", "group/Other.md").unwrap();
    assert!(listed(session, "group/Other.md", "topic/inner").is_some());

    session.rename("topic", "area").unwrap();
    assert!(listed(session, "group/Other.md", "area/inner").is_some());
    assert!(listed(session, "group/Other.md", "topic/inner").is_none());

    session.undo_rename().unwrap();
    assert!(listed(session, "group/Other.md", "topic/inner").is_some());
    assert!(listed(session, "group/Other.md", "area/inner").is_none());
}

#[test]
fn a_folder_list_is_kept_when_the_vault_is_reopened_and_its_folder_is_gone() {
    let fixture = open();
    fixture
        .session
        .set_note_folder("group/Entry.md", "topic", Some(&[]))
        .unwrap();
    drop(fixture.session);
    fs::remove_dir_all(fixture.vault.path().join("topic")).unwrap();

    let session = VaultSession::open(fixture.vault.path(), fixture.data.path(), |_| {}).unwrap();
    session.wait_for_index_barrier().unwrap();
    assert!(listed(&session, "group/Entry.md", "topic").is_some());
    session
        .set_note_folder("group/Entry.md", "topic", None)
        .unwrap();
    assert!(listed(&session, "group/Entry.md", "topic").is_none());
}

#[test]
fn a_folder_or_heading_that_is_not_there_is_refused_and_records_nothing() {
    let fixture = open();
    let session = &fixture.session;
    assert!(session
        .set_note_folder("group/Entry.md", "missing", Some(&[]))
        .is_err());
    assert!(session
        .set_note_folder("group/Entry.md", "group/Entry.md", Some(&[]))
        .is_err());
    assert!(session
        .set_note_folder("group/Entry.md", "../out", Some(&[]))
        .is_err());
    assert!(session
        .set_note_folder("group/Entry.md", "topic", Some(&["nothing".into()]))
        .is_err());
    assert!(session.note_folders().unwrap().notes.is_empty());
}
