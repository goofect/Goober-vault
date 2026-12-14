use std::fs;
use std::sync::{Arc, Barrier};

use tempfile::TempDir;
use yrs::{ArrayPrelim, Doc, OffsetKind, Options, ReadTxn, StateVector, Text, Transact};

use crate::{VaultSession, source_offset::SourceEdit};

const KEY: &str = "vault:Alpha.md";
const INITIAL: &str = "\u{feff}a😀\r\nb";

fn open_live(source: &str) -> (TempDir, TempDir, VaultSession) {
    let vault = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    fs::write(vault.path().join("Alpha.md"), source).unwrap();
    let session = VaultSession::open(vault.path(), data.path(), |_| {}).unwrap();
    session.live_open(KEY, "Alpha.md", None, 1).unwrap();
    (vault, data, session)
}

fn apply(text: &str, edits: &[SourceEdit]) -> String {
    crate::source_offset::SourceOffsetMap::new(text.as_bytes())
        .unwrap()
        .apply_editor_edits(edits)
        .unwrap()
}

#[test]
fn yrs_binding_tracks_stage_four_edits_and_applies_remote_changes_without_echo() {
    let (owner_vault, _owner_data, owner) = open_live(INITIAL);
    let (peer_vault, _peer_data, peer) = open_live(INITIAL);

    let seeded = owner.collab_bind(KEY, None, 1).unwrap();
    assert!(seeded.edits.is_empty());
    let snapshot = seeded.initial_update.unwrap();
    let joined = peer.collab_bind(KEY, Some(&snapshot), 1).unwrap();
    assert!(joined.edits.is_empty());

    let owner_text = "a😀\nZb";
    let local = SourceEdit {
        from: 4,
        to: 4,
        insert: "Z".into(),
    };
    owner.live_edit(KEY, 2, &[vec![local]]).unwrap();
    let updates = owner.collab_take_local_updates(KEY).unwrap();
    assert_eq!(updates.len(), 1);

    let received = peer
        .collab_apply_remote_update(KEY, &updates[0], 2)
        .unwrap();
    assert_eq!(apply("a😀\nb", &received.edits), owner_text);
    assert_eq!(apply(INITIAL, &received.edits), "\u{feff}a😀\r\nZb");
    assert_eq!(received.parse.revision, 2);
    assert!(peer.collab_take_local_updates(KEY).unwrap().is_empty());

    let append = SourceEdit {
        from: 6,
        to: 6,
        insert: "!".into(),
    };
    peer.live_edit(KEY, 3, &[vec![append]]).unwrap();
    let peer_updates = peer.collab_take_local_updates(KEY).unwrap();
    assert_eq!(peer_updates.len(), 1);
    let received = owner
        .collab_apply_remote_update(KEY, &peer_updates[0], 3)
        .unwrap();
    assert_eq!(apply(owner_text, &received.edits), "a😀\nZb!");
    assert_eq!(received.parse.revision, 3);

    // Session edits remain drafts; binding or exchanging Yrs updates never writes Markdown.
    assert_eq!(
        fs::read(owner_vault.path().join("Alpha.md")).unwrap(),
        INITIAL.as_bytes()
    );
    assert_eq!(
        fs::read(peer_vault.path().join("Alpha.md")).unwrap(),
        INITIAL.as_bytes()
    );
}

#[test]
fn yrs_binding_refuses_malformed_updates_and_does_not_activate_by_default() {
    let (_vault, _data, session) = open_live(INITIAL);
    assert!(session.collab_take_local_updates(KEY).is_err());
    let bound = session.collab_bind(KEY, None, 1).unwrap();
    assert!(bound.initial_update.is_some());
    assert!(session.collab_apply_remote_update(KEY, &[0xff], 2).is_err());
    assert!(session.collab_take_local_updates(KEY).unwrap().is_empty());
}

#[test]
fn joining_a_newer_snapshot_returns_a_remote_session_edit() {
    let (_owner_vault, _owner_data, owner) = open_live("new😀\r\n");
    let (_peer_vault, _peer_data, peer) = open_live("old\r\n");
    let snapshot = owner
        .collab_bind(KEY, None, 1)
        .unwrap()
        .initial_update
        .unwrap();

    let joined = peer.collab_bind(KEY, Some(&snapshot), 2).unwrap();

    assert_eq!(apply("old\n", &joined.edits), "new😀\n");
    assert_eq!(joined.parse.revision, 2);
    assert!(peer.collab_take_local_updates(KEY).unwrap().is_empty());
}

#[test]
fn concurrent_peer_edits_converge_when_each_receives_the_other_update() {
    let (_owner_vault, _owner_data, owner) = open_live("abcd");
    let (_peer_vault, _peer_data, peer) = open_live("abcd");
    let snapshot = owner
        .collab_bind(KEY, None, 1)
        .unwrap()
        .initial_update
        .unwrap();
    peer.collab_bind(KEY, Some(&snapshot), 1).unwrap();

    owner
        .live_edit(
            KEY,
            2,
            &[vec![SourceEdit {
                from: 1,
                to: 1,
                insert: "X".into(),
            }]],
        )
        .unwrap();
    peer.live_edit(
        KEY,
        2,
        &[vec![SourceEdit {
            from: 3,
            to: 3,
            insert: "Y".into(),
        }]],
    )
    .unwrap();

    let owner_update = owner.collab_take_local_updates(KEY).unwrap().remove(0);
    let peer_update = peer.collab_take_local_updates(KEY).unwrap().remove(0);
    let owner_remote = owner
        .collab_apply_remote_update(KEY, &peer_update, 3)
        .unwrap();
    let peer_remote = peer
        .collab_apply_remote_update(KEY, &owner_update, 3)
        .unwrap();
    let merged = "aXbcYd";
    assert_eq!(apply("aXbcd", &owner_remote.edits), merged);
    assert_eq!(apply("abcYd", &peer_remote.edits), merged);

    owner
        .live_edit(
            KEY,
            4,
            &[vec![SourceEdit {
                from: 6,
                to: 6,
                insert: "!".into(),
            }]],
        )
        .unwrap();
    let followup = owner.collab_take_local_updates(KEY).unwrap().remove(0);
    let peer_followup = peer.collab_apply_remote_update(KEY, &followup, 4).unwrap();
    assert_eq!(apply(merged, &peer_followup.edits), "aXbcYd!");
}

#[test]
fn empty_snapshot_cannot_replace_an_unrelated_nonempty_session() {
    let (_vault, _data, session) = open_live("entry\n");
    let (_empty_vault, _empty_data, empty) = open_live("");
    let empty_snapshot = empty
        .collab_bind(KEY, None, 1)
        .unwrap()
        .initial_update
        .unwrap();

    assert!(session.collab_bind(KEY, Some(&empty_snapshot), 2).is_err());
    assert!(session.collab_take_local_updates(KEY).is_err());
}

#[test]
fn joining_a_shared_snapshot_refuses_a_dirty_local_session() {
    let (_vault, _data, session) = open_live("entry\n");
    let (_owner_vault, _owner_data, owner) = open_live("entry\n");
    let snapshot = owner
        .collab_bind(KEY, None, 1)
        .unwrap()
        .initial_update
        .unwrap();
    session
        .live_edit(
            KEY,
            2,
            &[vec![SourceEdit {
                from: 5,
                to: 5,
                insert: " local".into(),
            }]],
        )
        .unwrap();

    assert!(session.collab_bind(KEY, Some(&snapshot), 3).is_err());
    assert!(session.collab_take_local_updates(KEY).is_err());
    assert_eq!(session.live_parse(KEY).unwrap().revision, 2);
}

#[test]
fn remote_updates_without_text_changes_advance_revision_and_reject_replays() {
    let (_owner_vault, _owner_data, owner) = open_live("entry\n");
    let (_peer_vault, _peer_data, peer) = open_live("entry\n");
    let snapshot = owner
        .collab_bind(KEY, None, 1)
        .unwrap()
        .initial_update
        .unwrap();
    peer.collab_bind(KEY, Some(&snapshot), 1).unwrap();

    let accepted = peer.collab_apply_remote_update(KEY, &snapshot, 2).unwrap();
    assert!(accepted.edits.is_empty());
    assert_eq!(accepted.parse.revision, 2);
    assert!(matches!(
        peer.collab_apply_remote_update(KEY, &snapshot, 2),
        Err(crate::collab::CollabError::StaleRevision { current: 2, got: 2 })
    ));
}

#[test]
fn rejecting_a_non_text_remote_update_does_not_commit_yrs_state() {
    let (_vault, _data, session) = open_live("a");
    session.collab_bind(KEY, None, 1).unwrap();
    session
        .live_edit(
            KEY,
            2,
            &[vec![SourceEdit {
                from: 1,
                to: 1,
                insert: "L".into(),
            }]],
        )
        .unwrap();

    let remote = Doc::with_options(Options {
        offset_kind: OffsetKind::Utf16,
        ..Options::default()
    });
    let text = remote.get_or_insert_text("text");
    text.insert_embed(&mut remote.transact_mut(), 0, ArrayPrelim::default());
    let invalid_update = remote
        .transact()
        .encode_state_as_update_v1(&StateVector::default());

    assert!(matches!(
        session.collab_apply_remote_update(KEY, &invalid_update, 3),
        Err(crate::collab::CollabError::InvalidTextUpdate)
    ));
    assert_eq!(session.live_parse(KEY).unwrap().revision, 2);
    assert_eq!(session.collab_take_local_updates(KEY).unwrap().len(), 1);
    assert!(matches!(
        session.collab_apply_remote_update(KEY, &invalid_update, 3),
        Err(crate::collab::CollabError::InvalidTextUpdate)
    ));

    let next = session
        .live_edit(
            KEY,
            3,
            &[vec![SourceEdit {
                from: 2,
                to: 2,
                insert: "!".into(),
            }]],
        )
        .unwrap();
    assert_eq!(next.revision, 3);
    assert_eq!(session.collab_take_local_updates(KEY).unwrap().len(), 1);
}

#[test]
fn empty_sessions_converge_after_the_first_local_edit() {
    let (_owner_vault, _owner_data, owner) = open_live("");
    let (_peer_vault, _peer_data, peer) = open_live("");
    let snapshot = owner
        .collab_bind(KEY, None, 1)
        .unwrap()
        .initial_update
        .unwrap();
    peer.collab_bind(KEY, Some(&snapshot), 1).unwrap();

    owner
        .live_edit(
            KEY,
            2,
            &[vec![SourceEdit {
                from: 0,
                to: 0,
                insert: "😀".into(),
            }]],
        )
        .unwrap();
    let update = owner.collab_take_local_updates(KEY).unwrap().remove(0);
    let received = peer.collab_apply_remote_update(KEY, &update, 2).unwrap();

    assert_eq!(apply("", &received.edits), "😀");
    assert_eq!(received.parse.revision, 2);
    assert!(peer.collab_take_local_updates(KEY).unwrap().is_empty());
}

#[test]
fn unavailable_notes_do_not_create_collaboration_sessions() {
    let vault = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    fs::write(vault.path().join("unreadable.md"), [0xff]).unwrap();
    let session = VaultSession::open(vault.path(), data.path(), |_| {}).unwrap();

    assert!(session.live_open(KEY, "missing.md", None, 1).is_err());
    assert!(session.live_open(KEY, "unreadable.md", None, 1).is_err());
    assert!(matches!(
        session.collab_bind(KEY, None, 1),
        Err(crate::collab::CollabError::LiveSessionMissing(key)) if key == KEY
    ));
}

#[test]
fn racing_local_and_remote_edits_accepts_only_one_action_at_a_revision() {
    let (_owner_vault, _owner_data, owner) = open_live("abc");
    let (_vault, _data, session) = open_live("abc");
    let snapshot = owner
        .collab_bind(KEY, None, 1)
        .unwrap()
        .initial_update
        .unwrap();
    session.collab_bind(KEY, Some(&snapshot), 1).unwrap();
    owner
        .live_edit(
            KEY,
            2,
            &[vec![SourceEdit {
                from: 2,
                to: 2,
                insert: "R".into(),
            }]],
        )
        .unwrap();
    let remote_update = owner.collab_take_local_updates(KEY).unwrap().remove(0);

    let session = Arc::new(session);
    let barrier = Arc::new(Barrier::new(3));
    let local_session = Arc::clone(&session);
    let local_barrier = Arc::clone(&barrier);
    let local = std::thread::spawn(move || {
        local_barrier.wait();
        local_session.live_edit(
            KEY,
            2,
            &[vec![SourceEdit {
                from: 1,
                to: 1,
                insert: "L".into(),
            }]],
        )
    });
    let remote_session = Arc::clone(&session);
    let remote_barrier = Arc::clone(&barrier);
    let remote = std::thread::spawn(move || {
        remote_barrier.wait();
        remote_session.collab_apply_remote_update(KEY, &remote_update, 2)
    });
    barrier.wait();
    let local = local.join().unwrap();
    let remote = remote.join().unwrap();

    assert_ne!(local.is_ok(), remote.is_ok());
    if let Err(error) = &remote {
        assert!(matches!(
            error,
            crate::collab::CollabError::StaleRevision { current: 2, got: 2 }
        ));
    }
    assert_eq!(session.live_parse(KEY).unwrap().revision, 2);
    assert_eq!(
        session.collab_take_local_updates(KEY).unwrap().len(),
        usize::from(local.is_ok())
    );

    let next = session
        .live_edit(
            KEY,
            3,
            &[vec![SourceEdit {
                from: 4,
                to: 4,
                insert: "!".into(),
            }]],
        )
        .unwrap();
    assert_eq!(next.revision, 3);
    assert_eq!(session.collab_take_local_updates(KEY).unwrap().len(), 1);
}
