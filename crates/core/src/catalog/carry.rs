//! Moving block IDs along a change of a note, by what matching found (REQ-IDN-20).

use std::collections::HashSet;

use super::*;

/// A block of the note as this device last indexed it: its stored ID, if it had one, and
/// the fingerprint it had then.
pub(crate) type Before = Option<(String, BlockFingerprint)>;

impl Catalog {
    /// `pairs` says, for each block of the changed note, which block it was. An ID follows
    /// its pair. An ID that would attach to another block only because the text and the
    /// position read the same is left unattached here, for a person to decide.
    pub(crate) fn carry_matched(
        &self,
        before: &[Before],
        pairs: &[Option<usize>],
        fingerprints: &[BlockFingerprint],
    ) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let held = before
            .iter()
            .flatten()
            .map(|(id, _)| id.as_str())
            .collect::<HashSet<_>>();
        let mut carried = Vec::new();
        for (fingerprint, pair) in fingerprints.iter().zip(pairs) {
            let Some((id, was)) = pair.and_then(|old| before.get(old)?.as_ref()) else {
                continue;
            };
            let now = self.identity_for(fingerprint)?;
            // An ID already moved on, by an edit made here or synced in, stays where it was
            // put, and so does an ID the note did not have before.
            if now.as_ref() == Some(id)
                || self.identity_for(was)?.as_ref() != Some(id)
                || self.is_ambiguous(fingerprint)?
                || now.is_some_and(|now| !held.contains(now.as_str()))
            {
                continue;
            }
            carried.push((id.clone(), was.clone(), fingerprint.clone()));
        }
        self.transition_identities(&carried)?;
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
                    self.unbind_identity(id, fingerprint)?;
                }
            }
        }
        Ok(())
    }
}
