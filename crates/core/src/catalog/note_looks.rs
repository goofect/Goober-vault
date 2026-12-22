//! Catalog: which note has which look (REQ-WRK-30). A look is a style tag; how it is drawn
//! is in the vault's own stylesheet. The record names the note's ID, so it follows renames,
//! and it is not one of the note's properties.

use super::*;

/// One note's look, or that it has none. The newest event of a note counts.
pub(super) const LOOK_EVENT: &str = "note.look";

pub(super) fn note_looks_from_events(events: &[CatalogEvent]) -> HashMap<String, String> {
    let mut looks = HashMap::new();
    for event in events.iter().filter(|event| event.kind == LOOK_EVENT) {
        match event.payload.get("look").and_then(Value::as_str) {
            Some(look) if crate::style_maker::valid_style_tag(look) => {
                looks.insert(event.entity.clone(), look.to_owned());
            }
            _ => {
                looks.remove(&event.entity);
            }
        }
    }
    looks
}

/// Keeps the newest look event of each note.
pub(super) fn drop_old_looks(state: &mut Vec<CatalogEvent>) {
    let mut newest = HashMap::<String, (u64, String)>::new();
    for event in state.iter().filter(|event| event.kind == LOOK_EVENT) {
        let place = (event.lamport, event.key());
        let kept = newest
            .entry(event.entity.clone())
            .or_insert_with(|| place.clone());
        if place > *kept {
            *kept = place;
        }
    }
    state.retain(|event| {
        event.kind != LOOK_EVENT
            || newest
                .get(&event.entity)
                .is_some_and(|(_, key)| *key == event.key())
    });
}

impl Catalog {
    /// The look of every note that has one, by note ID.
    pub(crate) fn note_looks(&self) -> HashMap<String, String> {
        note_looks_from_events(&self.events.lock().unwrap())
    }

    /// Gives a note a look, or takes it away. Nothing is recorded when nothing changes.
    pub(crate) fn set_note_look(&self, note_id: &str, look: Option<&str>) -> Result<()> {
        if let Some(look) = look
            && !crate::style_maker::valid_style_tag(look)
        {
            return Err(Error::Catalog(format!("\"{look}\" is not a look's name")));
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        if self.note_looks().get(note_id).map(String::as_str) == look {
            return Ok(());
        }
        self.append(
            LOOK_EVENT,
            note_id,
            serde_json::json!({"note_id":note_id,"look":look}),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(lamport: u64, device: &str, note: &str, look: Option<&str>) -> CatalogEvent {
        CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device.into(),
            sequence: lamport,
            lamport,
            kind: LOOK_EVENT.into(),
            entity: note.into(),
            payload: serde_json::json!({"note_id":note,"look":look}),
        }
    }

    #[test]
    fn a_checkpoint_keeps_the_newest_look_of_each_note() {
        let events = [
            look(1, "a", "one", Some("alpha")),
            look(2, "b", "two", Some("alpha")),
            look(3, "a", "one", Some("beta")),
            look(4, "b", "two", None),
        ];
        let kept = compact_checkpoint_state(&events).unwrap();
        assert_eq!(
            kept.iter().map(|event| event.lamport).collect::<Vec<_>>(),
            [3, 4]
        );
        assert_eq!(
            note_looks_from_events(&kept),
            note_looks_from_events(&events)
        );
        assert_eq!(
            note_looks_from_events(&kept),
            HashMap::from([("one".to_owned(), "beta".to_owned())])
        );
    }
}
