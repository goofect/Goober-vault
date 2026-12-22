//! Moving block IDs along a change of a note, by what matching found (REQ-IDN-20).

use std::collections::HashSet;

use super::*;

/// A block of the note as this device last indexed it: its stored ID, if it had one, and
/// the fingerprint it had then.
pub(crate) type Before = Option<(String, BlockFingerprint)>;

impl Catalog {
    /// `pairs` says, for each block of the changed note, which block it was. An ID follows
    /// its pair. An ID that would attach to another block only because the text and the
    /// position read the same is left unattached, for a person to decide.
    ///
    /// `made_here` is an edit this app made: it says that a block is gone, so that is
    /// recorded where another ID takes the place. A change only seen is not evidence, and
    /// the ID is only unattached on this device (REQ-IDN-18).
    pub(crate) fn carry_matched(
        &self,
        before: &[Before],
        pairs: &[Option<usize>],
        fingerprints: &[BlockFingerprint],
        made_here: bool,
    ) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let held = before
            .iter()
            .flatten()
            .map(|(id, _)| id.as_str())
            .collect::<HashSet<_>>();
        let mut twins = repeated(before.iter().flatten().map(|(_, was)| was));
        twins.extend(repeated(fingerprints.iter()));
        let mut carried = Vec::new();
        for (fingerprint, pair) in fingerprints.iter().zip(pairs) {
            let Some((id, was)) = pair.and_then(|old| before.get(old)?.as_ref()) else {
                continue;
            };
            let now = self.identity_for(fingerprint)?;
            // An ID already moved on, by an edit made here or synced in, stays where it was
            // put, and so does an ID the note did not have before.
            if self.identity_for(was)?.as_ref() != Some(id)
                || self.is_ambiguous(fingerprint)?
                || now.as_ref().is_some_and(|now| !held.contains(now.as_str()))
            {
                continue;
            }
            // Where two blocks read the same, saying that an ID stayed is also evidence.
            let stayed = now.as_ref() == Some(id);
            if !stayed || (made_here && twins.contains(&fingerprint.content_hash)) {
                carried.push((id.clone(), was.clone(), fingerprint.clone()));
            }
        }
        let moving = carried
            .iter()
            .map(|(id, _, _)| id.clone())
            .collect::<HashSet<_>>();
        let mut displaced = Vec::new();
        for (_, _, to) in &carried {
            if let Some(there) = self.identity_for(to)?
                && !moving.contains(&there)
            {
                displaced.push((there, to.clone()));
            }
        }
        if made_here {
            let mut transitions = displaced
                .into_iter()
                .map(|(id, was)| {
                    // A rank no block has, so the text still suggests it in a review.
                    let mut gone = was.clone();
                    gone.occurrence_rank = u32::MAX - was.occurrence_rank;
                    (id, was, gone)
                })
                .collect::<Vec<_>>();
            transitions.append(&mut carried);
            self.transition_identities(&transitions)?;
        } else {
            self.unbind_identities(
                &displaced
                    .iter()
                    .map(|(id, fingerprint)| ((*id).clone(), (*fingerprint).clone()))
                    .collect::<Vec<_>>(),
            )?;
            self.transition_identities(&carried)?;
        }
        let mut left = Vec::new();
        for (at, fingerprint) in fingerprints.iter().enumerate() {
            let Some(now) = self.identity_for(fingerprint)? else {
                continue;
            };
            let key = fingerprint.key()?;
            for (old, block) in before.iter().enumerate() {
                if let Some((id, was)) = block
                    && *id == now
                    && pairs[at] != Some(old)
                    && was.key()? == key
                {
                    left.push((id.clone(), fingerprint.clone()));
                }
            }
        }
        self.unbind_identities(&left)
    }
}

/// The texts more than one of these blocks has.
fn repeated<'a>(fingerprints: impl Iterator<Item = &'a BlockFingerprint>) -> HashSet<String> {
    let mut seen = HashSet::new();
    fingerprints
        .filter(|fingerprint| !seen.insert(fingerprint.content_hash.as_str()))
        .map(|fingerprint| fingerprint.content_hash.clone())
        .collect()
}
