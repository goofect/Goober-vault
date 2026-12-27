//! A note's ID and URI under the vault's mapping (REQ-ONT-38).

use super::*;
use crate::mapping::{Mapped, Mapping, NoteName};

impl VaultSession {
    /// The note ID, which carries the relations the note states, and its IRI. `None` until
    /// the note is indexed. Reads only: nothing is written to the note or the catalog.
    pub fn note_name(&self, path: &str) -> Result<Option<NoteName>> {
        let _published = self.shared.published.read().unwrap();
        let mapping = Mapping::load(&self.shared.root)?;
        let predicates = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| Error::Catalog(error.to_string()))?;
        let facts = self.shared.reader.lock().unwrap().mapping_facts(false)?;
        let Some(note) = facts.notes.iter().find(|note| note.path == path) else {
            return Ok(None);
        };
        Ok(Mapped::new(&mapping, &predicates, &facts)
            .note_name(&note.id)
            .cloned())
    }
}
