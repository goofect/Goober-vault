//! Revision records: which block IDs sat where in one exact text of a note.
//!
//! A record is a positive claim, so it stays true however late a sync delivers it. A block's
//! position is a key only inside the recorded text (REQ-IDN-19, INV-ANCHOR-01).

use super::*;

/// Characters of a block kept, so a review can show what a value was on.
pub(crate) const EXCERPT_CHARS: usize = 120;
/// Records of one note that a checkpoint keeps.
pub(crate) const RECORDS_PER_NOTE: usize = 20;
pub(super) const RECORD_EVENT: &str = "revision.record";

/// How a record was made. When records disagree about one text, the later variant wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Made {
    Observed,
    App,
    Confirmed,
}

/// One block with a stored ID, as it was in the recorded text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RecordedBlock {
    pub block_id: String,
    pub fingerprint: BlockFingerprint,
    pub ordinal: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    pub excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RevisionRecord {
    /// Records follow the note, so a new note at a released path starts with none.
    pub note_id: String,
    pub path: String,
    /// Hash of the exact text the positions belong to.
    pub text: String,
    /// The records of this note that came before.
    #[serde(default)]
    pub parents: Vec<String>,
    pub made: Made,
    pub blocks: Vec<RecordedBlock>,
}

/// What an index pass saw of one note: its text, and the blocks that have stored IDs.
pub(crate) struct SeenNote {
    pub note_id: String,
    pub path: String,
    pub text: String,
    pub blocks: Vec<RecordedBlock>,
}

/// For each note ID and text, what was recorded: block key to block ID.
pub(crate) type RecordedBindings = HashMap<(String, String), BTreeMap<String, String>>;

/// The bindings the records hold. Records that disagree on a block at the same rank leave
/// that block out; a person settles it later.
fn recorded_bindings(events: &[CatalogEvent]) -> RecordedBindings {
    let aliases = alias_map_from_events(events);
    let mut claims = HashMap::<(String, String), BTreeMap<String, (Made, Option<String>)>>::new();
    for event in events.iter().filter(|event| event.kind == RECORD_EVENT) {
        let Ok(record) = RevisionRecord::deserialize(&event.payload) else {
            continue;
        };
        let note = claims.entry((record.note_id, record.text)).or_default();
        for block in record.blocks {
            let Ok(key) = block.fingerprint.key() else {
                continue;
            };
            let id = canonical_alias(&aliases, &block.block_id);
            match note.get_mut(&key) {
                Some((made, _)) if *made > record.made => {}
                Some((made, held)) if *made == record.made => {
                    if held.as_ref() != Some(&id) {
                        *held = None;
                    }
                }
                _ => {
                    note.insert(key, (record.made, Some(id)));
                }
            }
        }
    }
    claims
        .into_iter()
        .map(|(note, blocks)| {
            let blocks = blocks
                .into_iter()
                .filter_map(|(key, (_, id))| Some((key, id?)))
                .collect();
            (note, blocks)
        })
        .collect()
}

impl Catalog {
    /// The start of a block as the newest record of it has it.
    pub(crate) fn recorded_excerpt(&self, block_id: &str) -> Option<String> {
        self.recorded_place(block_id).map(|(_, excerpt)| excerpt)
    }

    /// The note and the start of a block, as the newest record of it has them.
    pub(super) fn recorded_place(&self, block_id: &str) -> Option<(String, String)> {
        let events = self.events.lock().unwrap();
        let aliases = alias_map_from_events(&events);
        let wanted = canonical_alias(&aliases, block_id);
        events
            .iter()
            .filter(|event| event.kind == RECORD_EVENT)
            .filter_map(|event| {
                let record = RevisionRecord::deserialize(&event.payload).ok()?;
                let block = record
                    .blocks
                    .into_iter()
                    .find(|block| canonical_alias(&aliases, &block.block_id) == wanted)?;
                Some(((event.lamport, event.key()), (record.path, block.excerpt)))
            })
            .max_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, place)| place)
    }

    /// The blocks with IDs in the newest record of a note.
    pub(crate) fn recorded_note_blocks(&self, note_id: &str) -> Vec<RecordedBlock> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.kind == RECORD_EVENT && event.entity == note_id)
            .filter_map(|event| {
                let record = RevisionRecord::deserialize(&event.payload).ok()?;
                Some(((event.lamport, event.key()), record.blocks))
            })
            .max_by(|a, b| a.0.cmp(&b.0))
            .map_or_else(Vec::new, |(_, blocks)| blocks)
    }

    /// Binds the blocks a note had to the same blocks of its text at a confirmed path, and
    /// returns their IDs. A block that is not there, or not alone there, stays a review.
    pub(crate) fn rebind_note_blocks(
        &self,
        note_id: &str,
        now: &[BlockFingerprint],
    ) -> Result<Vec<String>> {
        let blocks = self.recorded_note_blocks(note_id);
        let mut taken = vec![false; now.len()];
        let mut moves = Vec::new();
        for block in &blocks {
            let old = &block.fingerprint;
            let alike = (0..now.len())
                .filter(|&at| {
                    !taken[at]
                        && now[at].kind == old.kind
                        && now[at].content_hash == old.content_hash
                })
                .collect::<Vec<_>>();
            let same_place = alike.iter().copied().find(|&at| {
                now[at].heading_path == old.heading_path
                    && now[at].occurrence_rank == old.occurrence_rank
            });
            let only = (alike.len() == 1).then(|| alike[0]);
            if let Some(at) = same_place.or(only) {
                taken[at] = true;
                moves.push((block.block_id.clone(), old.clone(), now[at].clone()));
            }
        }
        self.transition_identities(&moves)?;
        Ok(moves.into_iter().map(|(id, _, _)| id).collect())
    }

    pub(crate) fn recorded_bindings(&self) -> RecordedBindings {
        recorded_bindings(&self.events.lock().unwrap())
    }

    /// Gives the blocks of a text that was recorded before the IDs recorded for it.
    pub(crate) fn restore_recorded(
        &self,
        records: &RecordedBindings,
        note_id: &str,
        text: &str,
        fingerprints: &[BlockFingerprint],
    ) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let Some(recorded) = records.get(&(note_id.to_string(), text.to_string())) else {
            return Ok(());
        };
        let claimed = recorded.values().collect::<HashSet<_>>();
        let mut restored = Vec::new();
        for fingerprint in fingerprints {
            let Some(id) = recorded.get(&fingerprint.key()?) else {
                continue;
            };
            let held = self.identity_for(fingerprint)?;
            // A block that now holds an ID the record does not know keeps it: two IDs for
            // one block are for a person to link, not for a restore to create.
            if self.is_ambiguous(fingerprint)?
                || held
                    .as_ref()
                    .is_some_and(|held| held == id || !claimed.contains(held))
            {
                continue;
            }
            restored.push((id.clone(), fingerprint.clone(), fingerprint.clone()));
        }
        self.transition_identities(&restored)
    }

    /// Records each text in which the IDs sit somewhere no record of it says yet.
    pub(crate) fn record_revisions(&self, seen: &[SeenNote], made: Made) -> Result<()> {
        if self.read_only || seen.is_empty() {
            return Ok(());
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let (known, mut latest) = {
            let events = self.events.lock().unwrap();
            let latest = events
                .iter()
                .filter(|event| event.kind == RECORD_EVENT)
                .map(|event| (event.entity.clone(), event.key()))
                .collect::<HashMap<_, _>>();
            (recorded_bindings(&events), latest)
        };
        for note in seen {
            let held = known.get(&(note.note_id.clone(), note.text.clone()));
            let mut unrecorded = held.is_none();
            for block in &note.blocks {
                let key = block.fingerprint.key()?;
                unrecorded |= held.and_then(|held| held.get(&key)) != Some(&block.block_id);
            }
            if !unrecorded {
                continue;
            }
            let record = RevisionRecord {
                note_id: note.note_id.clone(),
                path: note.path.clone(),
                text: note.text.clone(),
                parents: latest.get(&note.note_id).cloned().into_iter().collect(),
                made,
                blocks: note.blocks.clone(),
            };
            let payload =
                serde_json::to_value(record).map_err(|error| Error::Catalog(error.to_string()))?;
            let event = self.append(RECORD_EVENT, &note.note_id, payload)?;
            latest.insert(note.note_id.clone(), event.key());
        }
        Ok(())
    }
}

/// The blocks of one text that a record lists: those with a stored ID.
pub(crate) fn recorded_blocks(
    analysis: &crate::markdown::Analysis,
    fingerprints: &[BlockFingerprint],
    block_ids: &[String],
    text: &str,
) -> Vec<RecordedBlock> {
    analysis
        .blocks
        .iter()
        .zip(fingerprints)
        .zip(block_ids)
        .enumerate()
        .filter(|(_, (_, id))| !id.starts_with(PROVISIONAL_PREFIX))
        .map(|(ordinal, ((block, fingerprint), id))| RecordedBlock {
            block_id: id.clone(),
            fingerprint: fingerprint.clone(),
            ordinal: ordinal as u32,
            anchor: block.anchor.clone(),
            excerpt: text
                .get(block.byte_start as usize..block.byte_end as usize)
                .unwrap_or_default()
                .trim_end()
                .chars()
                .take(EXCERPT_CHARS)
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fingerprint() -> BlockFingerprint {
        let analysis = crate::markdown::analyze("a\n");
        let root = std::path::Path::new(".");
        crate::fingerprint::block_fingerprints_in(root, "A.md", "a\n", &analysis)[0].clone()
    }

    fn record(sequence: u64, made: Made, block_id: &str) -> CatalogEvent {
        let record = RevisionRecord {
            note_id: "note".into(),
            path: "A.md".into(),
            text: "text".into(),
            parents: Vec::new(),
            made,
            blocks: vec![RecordedBlock {
                block_id: block_id.into(),
                fingerprint: fingerprint(),
                ordinal: 0,
                anchor: None,
                excerpt: "a".into(),
            }],
        };
        CatalogEvent {
            format_version: FORMAT_VERSION,
            event_id: None,
            device_id: "device".into(),
            sequence,
            lamport: sequence,
            kind: RECORD_EVENT.into(),
            entity: "note".into(),
            payload: serde_json::to_value(record).unwrap(),
        }
    }

    fn bound(events: &[CatalogEvent]) -> Option<String> {
        recorded_bindings(events)[&("note".to_string(), "text".to_string())]
            .get(&fingerprint().key().unwrap())
            .cloned()
    }

    #[test]
    fn the_stronger_record_of_a_text_wins_and_equal_ones_that_differ_bind_nothing() {
        let observed = record(1, Made::Observed, "one");
        let confirmed = record(2, Made::Confirmed, "two");
        let other = record(3, Made::Observed, "three");

        assert_eq!(
            bound(&[observed.clone(), confirmed.clone()]),
            Some("two".into())
        );
        assert_eq!(bound(&[confirmed, observed.clone()]), Some("two".into()));
        assert_eq!(
            bound(&[observed.clone(), observed.clone()]),
            Some("one".into())
        );
        assert_eq!(bound(&[observed, other]), None);
    }

    #[test]
    fn a_checkpoint_keeps_only_the_newest_records_of_a_note() {
        let events = (1..=RECORDS_PER_NOTE as u64 + 3)
            .map(|sequence| record(sequence, Made::Observed, "one"))
            .collect::<Vec<_>>();

        let kept = compact_checkpoint_state(&events).unwrap();

        assert_eq!(kept.len(), RECORDS_PER_NOTE);
        assert_eq!(kept.iter().map(|event| event.sequence).min(), Some(4));
    }
}
