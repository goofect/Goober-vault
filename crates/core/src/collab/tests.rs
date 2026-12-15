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

// ---- W7 steps 2 to 6: logs, opt-in, materialization, backoff, conflicts, undo ----

mod shared {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;

    use tempfile::TempDir;

    use crate::VaultSession;
    use crate::collab::{
        Backoff, CollabConfig, CollabState, CollabSync, EntryKind, Eol, LogWriter, Marker,
        TextStyle, decode_component, encode_component, entity_dir, read_log,
    };
    use crate::source_offset::SourceEdit;

    const NOTE: &str = "Shared/Alpha.md";
    const KEY: &str = "alpha";

    /// One vault folder, as a sync provider would show it on every device.
    struct Vault {
        dir: TempDir,
    }

    /// One device: its own app-data folder (so its own device ID) and a live session.
    struct Device {
        _data: TempDir,
        session: VaultSession,
        revision: u32,
    }

    impl Vault {
        fn new(source: &str) -> Vault {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir_all(dir.path().join("Shared")).unwrap();
            fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
            fs::write(dir.path().join(NOTE), source).unwrap();
            fs::write(
                dir.path().join(".notes-app/collab.json"),
                r#"{"folders": ["Shared"]}"#,
            )
            .unwrap();
            Vault { dir }
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn note(&self) -> String {
            fs::read_to_string(self.path().join(NOTE)).unwrap()
        }

        fn device(&self) -> Device {
            let data = tempfile::tempdir().unwrap();
            let session = VaultSession::open(self.path(), data.path(), |_| {}).unwrap();
            session.live_open(KEY, NOTE, None, 1).unwrap();
            Device {
                _data: data,
                session,
                revision: 1,
            }
        }
    }

    impl Device {
        fn next(&mut self) -> u32 {
            self.revision += 1;
            self.revision
        }

        fn open(&mut self) -> CollabSync {
            let revision = self.next();
            self.session.collab_open(KEY, revision).unwrap()
        }

        fn type_at(&mut self, at: u32, text: &str) {
            let revision = self.next();
            self.session
                .live_edit(
                    KEY,
                    revision,
                    &[vec![SourceEdit {
                        from: at,
                        to: at,
                        insert: text.into(),
                    }]],
                )
                .unwrap();
        }

        fn pull(&mut self) -> CollabSync {
            let revision = self.next();
            self.session.collab_pull(KEY, revision).unwrap()
        }

        fn materialize(&self) -> CollabSync {
            self.session.collab_materialize(KEY).unwrap()
        }

        fn editor_text(&self) -> String {
            self.session.collab_inspect(KEY).0
        }

        fn shared_text(&self) -> String {
            self.session.collab_inspect(KEY).1.unwrap()
        }

        fn entity(&self) -> String {
            self.session.collab_inspect(KEY).2.unwrap()
        }

        fn device_id(&self) -> String {
            self.session.collab_inspect(KEY).3
        }
    }

    #[test]
    fn opt_in_is_declared_per_vault_or_folder_and_off_by_default() {
        assert!(!CollabConfig::default().covers("Alpha.md"));
        let folders = CollabConfig::parse(br#"{"folders": ["Shared/", "Team/Plans"]}"#).unwrap();
        assert!(folders.covers("Shared/Alpha.md"));
        assert!(folders.covers("Team/Plans/x/Beta.md"));
        assert!(!folders.covers("SharedNot/Alpha.md"));
        assert!(!folders.covers("Team/Alpha.md"));
        assert!(!folders.covers("Shared"));
        let vault = CollabConfig::parse(br#"{"vault": true}"#).unwrap();
        assert!(vault.covers("Alpha.md"));
        assert!(!vault.covers(".notes-app/views/a.md"));
        assert!(CollabConfig::parse(br#"{"folders": ["../out"]}"#).is_err());
        assert!(CollabConfig::parse(br#"{"folders": [""]}"#).is_err());
        assert!(CollabConfig::parse(br#"{"vault": true, "extra": 1}"#).is_err());
        assert!(CollabConfig::parse(b"{").is_err());

        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            CollabConfig::load(dir.path()),
            (CollabConfig::default(), None)
        );
        fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
        fs::write(dir.path().join(".notes-app/collab.json"), "{bad").unwrap();
        let (config, problem) = CollabConfig::load(dir.path());
        assert_eq!(config, CollabConfig::default());
        assert!(problem.unwrap().contains("collab.json"));
    }

    #[test]
    fn a_note_outside_the_opt_in_stays_local_and_writes_no_log() {
        let vault = Vault::new("text\n");
        fs::write(vault.path().join("Other.md"), "other\n").unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(vault.path(), data.path(), |_| {}).unwrap();
        session.live_open("other", "Other.md", None, 1).unwrap();
        assert_eq!(
            session.collab_open("other", 2).unwrap().state,
            CollabState::Off
        );
        session
            .live_edit(
                "other",
                3,
                &[vec![SourceEdit {
                    from: 0,
                    to: 0,
                    insert: "x".into(),
                }]],
            )
            .unwrap();
        assert!(!vault.path().join(".notes-app/yrs").exists());
        assert_eq!(
            session.collab_pull("other", 4).unwrap().state,
            CollabState::Off
        );
    }

    #[test]
    fn backoff_follows_d118() {
        let nominal: Vec<u64> = (0..10).map(Backoff::nominal_ms).collect();
        assert_eq!(
            nominal,
            [250, 500, 1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]
        );
        assert_eq!(Backoff::nominal_ms(u32::MAX), 30_000);
        assert_eq!(Backoff::jittered_ms(1000, 0.0), 800);
        assert_eq!(Backoff::jittered_ms(1000, 1.0), 1200);
        assert_eq!(Backoff::jittered_ms(1000, 0.5), 1000);
        assert_eq!(Backoff::jittered_ms(30_000, 1.0), 30_000);
        assert_eq!(Backoff::jittered_ms(30_000, 0.0), 24_000);
        let mut backoff = Backoff::default();
        for attempt in 0..12 {
            let delay = backoff.next_delay().as_millis() as u64;
            let nominal = Backoff::nominal_ms(attempt);
            assert!(delay >= nominal * 8 / 10 && delay <= (nominal * 12 / 10).min(30_000));
        }
        backoff.reset();
        assert_eq!(backoff.next_with(0.5).as_millis(), 250);
    }

    #[test]
    fn style_renders_exact_bytes_and_refuses_mixed_endings() {
        let crlf = TextStyle::of("\u{feff}a\r\nb\r\n").unwrap();
        assert_eq!(
            crlf,
            TextStyle {
                bom: true,
                eol: Eol::Crlf
            }
        );
        assert_eq!(crlf.render("a\nb\n"), "\u{feff}a\r\nb\r\n");
        assert_eq!(TextStyle::of("one line").unwrap().eol, Eol::Lf);
        assert_eq!(TextStyle::of("a\rb").unwrap().render("a\nb"), "a\rb");
        assert_eq!(TextStyle::of("a\r\nb\nc"), None);
    }

    #[test]
    fn log_names_round_trip_and_entries_are_immutable() {
        for id in ["dev-1:42", "a_b", "ünï/x", ""] {
            assert_eq!(decode_component(&encode_component(id)).as_deref(), Some(id));
            assert!(
                encode_component(id)
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let mut writer = LogWriter::open(dir.path(), "note:1", "dev-a").unwrap();
        assert_eq!(writer.append(EntryKind::Update, None, b"one").unwrap(), 1);
        assert_eq!(writer.append(EntryKind::Update, None, b"two").unwrap(), 2);
        // A second writer for the same folder (a second window) never replaces an entry.
        let mut stale = LogWriter::open(dir.path(), "note:1", "dev-a").unwrap();
        writer.append(EntryKind::Update, None, b"three").unwrap();
        assert!(stale.append(EntryKind::Update, None, b"other").is_err());
        assert_eq!(stale.next_sequence(), 4);
        let read = read_log(dir.path(), "note:1", &BTreeMap::new()).unwrap();
        let updates: Vec<&[u8]> = read.entries.iter().map(|e| e.update.as_slice()).collect();
        assert_eq!(updates, [&b"one"[..], b"two", b"three"]);
        assert!(read.incomplete.is_empty());
        let after = BTreeMap::from([("dev-a".to_string(), 2)]);
        let read = read_log(dir.path(), "note:1", &after).unwrap();
        assert_eq!(read.entries.len(), 1);
        assert_eq!(read.entries[0].sequence, 3);
    }

    #[test]
    fn a_gap_or_a_damaged_entry_stops_that_device_without_skipping() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = LogWriter::open(dir.path(), "n", "dev-a").unwrap();
        let mut b = LogWriter::open(dir.path(), "n", "dev-b").unwrap();
        for update in [&b"1"[..], b"2", b"3"] {
            a.append(EntryKind::Update, None, update).unwrap();
            b.append(EntryKind::Update, None, update).unwrap();
        }
        let folder_a = entity_dir(dir.path(), "n").join("dev-a");
        let folder_b = entity_dir(dir.path(), "n").join("dev-b");
        // dev-a: entry 2 has not arrived; entry 3 has.
        fs::remove_file(folder_a.join("000000000002.json")).unwrap();
        // dev-b: entry 2 arrived cut short.
        let full = fs::read(folder_b.join("000000000002.json")).unwrap();
        fs::write(folder_b.join("000000000002.json"), &full[..full.len() / 2]).unwrap();
        let read = read_log(dir.path(), "n", &BTreeMap::new()).unwrap();
        let seen: Vec<(String, u64)> = read
            .entries
            .iter()
            .map(|e| (e.device_id.clone(), e.sequence))
            .collect();
        assert_eq!(seen, [("dev-a".into(), 1), ("dev-b".into(), 1)]);
        let stops: Vec<(String, u64)> = read
            .incomplete
            .iter()
            .map(|i| (i.device_id.clone(), i.sequence))
            .collect();
        assert_eq!(stops, [("dev-a".into(), 2), ("dev-b".into(), 2)]);

        // A wrong hash and an unknown format are also stops, never skips.
        let mut entry: serde_json::Value = serde_json::from_slice(&full).unwrap();
        entry["update_hash"] = "00".into();
        fs::write(folder_b.join("000000000002.json"), entry.to_string()).unwrap();
        let read = read_log(
            dir.path(),
            "n",
            &BTreeMap::from([("dev-a".into(), 3), ("dev-b".into(), 1)]),
        )
        .unwrap();
        assert!(read.entries.is_empty());
        assert!(read.incomplete[0].reason.contains("hash"));
        entry["format_version"] = 2.into();
        fs::write(folder_b.join("000000000002.json"), entry.to_string()).unwrap();
        let read = read_log(
            dir.path(),
            "n",
            &BTreeMap::from([("dev-a".into(), 3), ("dev-b".into(), 1)]),
        )
        .unwrap();
        assert!(read.incomplete[0].reason.contains("format version 2"));
    }

    #[test]
    fn lease_is_held_until_it_expires() {
        let mut marker = Marker::default();
        assert!(!marker.held_by_other("a", 0));
        marker.take("a", 1_000);
        assert!(!marker.held_by_other("a", 2_000));
        assert!(marker.held_by_other("b", 2_000));
        assert!(!marker.held_by_other("b", 1_000 + crate::collab::LEASE_MS));
    }

    #[test]
    fn two_devices_converge_on_the_same_markdown_bytes() {
        let vault = Vault::new("\u{feff}first\r\nsecond\r\n");
        let mut a = vault.device();
        let mut b = vault.device();
        assert_eq!(a.open().state, CollabState::Synced);
        let joined = b.open();
        assert_eq!(joined.state, CollabState::Synced);
        assert!(joined.batches.is_empty(), "same text: nothing to catch up");
        assert_eq!(a.entity(), b.entity());

        // Concurrent edits on both devices before either sees the other's.
        a.type_at(0, "A ");
        b.type_at(12, "B");
        let to_a = a.pull();
        let to_b = b.pull();
        assert_eq!(to_a.state, CollabState::Synced);
        assert_eq!(to_a.batches.len(), 1);
        assert_eq!(to_b.batches.len(), 1);
        assert_eq!(a.editor_text(), b.editor_text());
        assert_eq!(a.editor_text(), "A first\nsecondB\n");
        assert_eq!(a.shared_text(), a.editor_text());

        // One device writes; the other recognises the write and does not write again.
        let before = vault.note();
        assert_eq!(a.materialize().state, CollabState::Synced);
        let written = vault.note();
        assert_ne!(written, before);
        assert_eq!(written, "\u{feff}A first\r\nsecondB\r\n");
        let mtime = fs::metadata(vault.path().join(NOTE))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(b.materialize().state, CollabState::Synced);
        assert_eq!(a.materialize().state, CollabState::Synced);
        assert_eq!(vault.note(), written);
        assert_eq!(
            fs::metadata(vault.path().join(NOTE))
                .unwrap()
                .modified()
                .unwrap(),
            mtime,
            "no second write and no loop"
        );
        // Pulling again finds nothing new.
        assert!(a.pull().batches.is_empty());
        assert!(b.pull().batches.is_empty());
    }

    #[test]
    fn devices_that_seed_the_same_text_at_once_do_not_duplicate_it() {
        let vault = Vault::new("hello\n");
        let mut a = vault.device();
        let mut b = vault.device();
        // Neither log exists yet: both open "first" because their seeds race.
        let first = a.open();
        let entity = a.entity();
        fs::rename(
            entity_dir(vault.path(), &entity),
            vault.path().join("hidden-log"),
        )
        .unwrap();
        b.open();
        let b_dir = entity_dir(vault.path(), &entity).join(encode_component(&b.device_id()));
        let a_dir = entity_dir(vault.path(), &entity).join(encode_component(&a.device_id()));
        fs::rename(
            vault
                .path()
                .join("hidden-log")
                .join(encode_component(&a.device_id())),
            &a_dir,
        )
        .unwrap();
        assert!(b_dir.exists());
        assert_eq!(first.state, CollabState::Synced);
        a.pull();
        b.pull();
        assert_eq!(a.shared_text(), "hello\n");
        assert_eq!(b.shared_text(), "hello\n");
    }

    #[test]
    fn different_starting_texts_are_never_merged() {
        let vault = Vault::new("one\n");
        let mut a = vault.device();
        a.open();
        let entity = a.entity();
        let mut other = LogWriter::open(vault.path(), &entity, "dev-elsewhere").unwrap();
        other
            .append(
                EntryKind::Seed,
                TextStyle::of("x"),
                &crate::collab::seed_update("two\n"),
            )
            .unwrap();
        let pulled = a.pull();
        assert!(matches!(pulled.state, CollabState::Unsupported { .. }));
        assert_eq!(a.shared_text(), "one\n");
        let mut b = vault.device();
        assert!(matches!(b.open().state, CollabState::Unsupported { .. }));
    }

    #[test]
    fn mixed_line_endings_and_unsaved_text_keep_a_local_session() {
        let vault = Vault::new("a\r\nb\nc");
        let mut a = vault.device();
        assert!(matches!(a.open().state, CollabState::Unsupported { .. }));
        assert!(!vault.path().join(".notes-app/yrs").exists());

        let vault = Vault::new("text\n");
        let mut b = vault.device();
        b.type_at(0, "draft ");
        assert!(matches!(b.open().state, CollabState::Unsupported { .. }));
    }

    #[test]
    fn a_partly_synced_peer_update_waits_with_backoff_then_applies() {
        let vault = Vault::new("base\n");
        let mut a = vault.device();
        let mut b = vault.device();
        a.open();
        b.open();
        a.type_at(0, "1");
        a.type_at(1, "2");
        let folder = entity_dir(vault.path(), &a.entity()).join(encode_component(&a.device_id()));
        let last = folder.join("000000000003.json");
        let full = fs::read(&last).unwrap();
        fs::write(&last, &full[..full.len() - 5]).unwrap();
        let pulled = b.pull();
        match pulled.state {
            CollabState::Waiting { retry_in_ms, .. } => {
                assert!((200..=300).contains(&retry_in_ms), "{retry_in_ms}");
            }
            other => panic!("expected waiting, got {other:?}"),
        }
        assert_eq!(b.editor_text(), "1base\n", "the complete update applies");
        let again = b.pull();
        match again.state {
            CollabState::Waiting { retry_in_ms, .. } => {
                assert!((400..=600).contains(&retry_in_ms), "{retry_in_ms}");
            }
            other => panic!("expected waiting, got {other:?}"),
        }
        fs::write(&last, &full).unwrap();
        let done = b.pull();
        assert_eq!(done.state, CollabState::Synced);
        assert_eq!(b.editor_text(), "12base\n");
    }

    #[test]
    fn another_devices_live_lease_means_it_writes_and_release_hands_over() {
        let vault = Vault::new("base\n");
        let mut a = vault.device();
        let mut b = vault.device();
        a.open();
        b.open();
        a.type_at(0, "x");
        assert_eq!(a.materialize().state, CollabState::Synced);
        assert_eq!(vault.note(), "xbase\n");
        b.pull();
        b.type_at(0, "y");
        a.pull();
        // a holds the lease: b leaves the file to a.
        assert_eq!(b.materialize().state, CollabState::Synced);
        assert_eq!(vault.note(), "xbase\n");
        a.materialize();
        assert_eq!(vault.note(), "yxbase\n");
        // a closes its note: the lease is released and b writes its next edit.
        a.session.live_close(KEY);
        b.type_at(0, "z");
        b.materialize();
        assert_eq!(vault.note(), "zyxbase\n");
    }

    #[test]
    fn an_external_edit_pauses_writing_until_the_compare_is_resolved() {
        let vault = Vault::new("base\n");
        let mut a = vault.device();
        let mut b = vault.device();
        a.open();
        b.open();
        a.type_at(0, "x");
        a.materialize();
        fs::write(vault.path().join(NOTE), "outside\n").unwrap();
        a.type_at(0, "y");
        let paused = a.materialize();
        let CollabState::Paused { disk_hash } = paused.state else {
            panic!("expected a pause, got {:?}", paused.state);
        };
        assert_eq!(vault.note(), "outside\n", "nothing is overwritten");
        // Every device sees the pause, even while the holder's lease lasts.
        b.pull();
        assert!(matches!(b.materialize().state, CollabState::Paused { .. }));
        assert!(matches!(a.materialize().state, CollabState::Paused { .. }));
        // A compare against a newer disk version is refused.
        let revision = a.next();
        assert_eq!(
            a.session
                .collab_resolve(KEY, revision, "merged\n", "stale")
                .unwrap_err()
                .code(),
            "stale_disk"
        );
        let revision = a.next();
        let resolved = a
            .session
            .collab_resolve(KEY, revision, "yx outside\n", &disk_hash)
            .unwrap();
        assert_eq!(resolved.state, CollabState::Synced);
        assert_eq!(vault.note(), "yx outside\n");
        assert_eq!(a.editor_text(), "yx outside\n");
        let pulled = b.pull();
        assert_eq!(pulled.batches.len(), 1);
        assert_eq!(b.editor_text(), "yx outside\n");
        assert_eq!(b.materialize().state, CollabState::Synced);
    }

    #[test]
    fn undo_reverts_only_this_devices_edits() {
        let vault = Vault::new("base\n");
        let mut a = vault.device();
        let mut b = vault.device();
        a.open();
        b.open();
        a.type_at(0, "A");
        b.pull();
        b.type_at(5, "B");
        a.pull();
        assert_eq!(a.editor_text(), "AbaseB\n");
        let revision = a.next();
        let undone = a.session.collab_undo(KEY, revision, false).unwrap();
        assert_eq!(undone.batches.len(), 1);
        assert_eq!(a.editor_text(), "baseB\n", "the peer's B stays");
        assert!(undone.can_redo);
        b.pull();
        assert_eq!(b.editor_text(), "baseB\n");
        let revision = a.next();
        a.session.collab_undo(KEY, revision, true).unwrap();
        assert_eq!(a.editor_text(), "AbaseB\n");
        // Nothing of b's to undo on a.
        let revision = a.next();
        a.session.collab_undo(KEY, revision, false).unwrap();
        let revision = a.next();
        let nothing = a.session.collab_undo(KEY, revision, false).unwrap();
        assert!(nothing.batches.is_empty());
        assert_eq!(a.editor_text(), "baseB\n");
    }

    #[test]
    fn a_device_that_reopens_continues_its_own_log() {
        let vault = Vault::new("base\n");
        let mut a = vault.device();
        a.open();
        a.type_at(0, "1");
        a.session.live_close(KEY);
        a.session.live_open(KEY, NOTE, None, 100).unwrap();
        a.revision = 100;
        let reopened = a.open();
        assert_eq!(
            reopened.batches,
            vec![vec![SourceEdit {
                from: 0,
                to: 0,
                insert: "1".into()
            }]]
        );
        a.type_at(1, "2");
        let read = read_log(vault.path(), &a.entity(), &BTreeMap::new()).unwrap();
        let own: Vec<u64> = read.entries.iter().map(|e| e.sequence).collect();
        assert_eq!(own, [1, 2, 3]);
        assert!(read.incomplete.is_empty());
    }
}
