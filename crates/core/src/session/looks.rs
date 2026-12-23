//! Looks for single notes (REQ-WRK-30): the stylesheet holds them and the catalog says
//! which note has which.

use super::*;
use crate::free_form::STYLESHEET_PATH;
use crate::looks::{LookChange, LookTarget, NoteLooks, change_look, read_looks, read_stylesheet};

impl VaultSession {
    /// Every look, and the note paths that have one.
    pub fn note_looks(&self) -> Result<NoteLooks> {
        self.shared.catalog.refresh()?;
        let given = self.shared.catalog.note_looks();
        Ok(NoteLooks {
            looks: read_looks(&read_stylesheet(&self.shared.root)?.unwrap_or_default()),
            notes: self
                .shared
                .catalog
                .note_identity_records()
                .into_iter()
                .filter(|identity| !identity.orphaned)
                .filter_map(|identity| {
                    given
                        .get(&identity.id)
                        .map(|look| (identity.path, look.clone()))
                })
                .collect(),
        })
    }

    /// Gives the notes at `paths` one look, or takes theirs away. No note's file is touched.
    pub fn set_note_look<P: AsRef<str>>(
        &self,
        paths: &[P],
        look: Option<&str>,
    ) -> Result<NoteLooks> {
        self.writable()?;
        let vault = self.vault();
        for path in paths {
            if vault.lookup(path.as_ref())?.kind != EntryKind::Note {
                return Err(Error::NotANote(path.as_ref().to_owned()));
            }
        }
        for path in paths {
            let note = self.shared.catalog.ensure_note_identity(path.as_ref())?;
            self.shared.catalog.set_note_look(&note, look)?;
        }
        self.note_looks()
    }

    /// Changes some properties of one look in the stylesheet as it is now. Every other byte
    /// of the file stays, and a file that changes meanwhile is read and changed again.
    pub fn change_look(
        &self,
        target: LookTarget,
        name: &str,
        changes: &[LookChange],
    ) -> Result<NoteLooks> {
        self.write_stylesheet(|source| change_look(source, target, name, changes))?;
        self.note_looks()
    }

    fn write_stylesheet(&self, change: impl Fn(&str) -> Result<String>) -> Result<()> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let root = &self.shared.root;
        for _ in 0..3 {
            let source = read_stylesheet(root)?;
            let next = change(source.as_deref().unwrap_or_default())?;
            if next == source.as_deref().unwrap_or_default() {
                return Ok(());
            }
            let directory = crate::catalog::ensure_vault_dir(root, Path::new(".notes-app/themes"))?;
            let path = directory.join("free-form.css");
            debug_assert_eq!(path, root.join(STYLESHEET_PATH));
            let written = match &source {
                Some(source) => {
                    let hash = blake3::hash(source.as_bytes()).to_hex().to_string();
                    crate::note::write_atomic_in_root(&path, root, next.as_bytes(), &hash)
                        .map(|other| other.is_none())
                }
                None => match crate::catalog::write_new_atomic(&path, next.as_bytes()) {
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                    made => made.map(|()| true),
                },
            }
            .map_err(|source| crate::note::write_error(&path, source))?;
            if written {
                return Ok(());
            }
        }
        Err(Error::StalePlan(
            "the CSS file keeps changing, so nothing was written".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(property: &str, value: &str) -> LookChange {
        LookChange {
            property: property.into(),
            value: Some(value.into()),
        }
    }

    struct Fixture {
        vault: tempfile::TempDir,
        _data: tempfile::TempDir,
        session: VaultSession,
    }

    fn fixture() -> Fixture {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        fs::write(vault.path().join("Alpha.md"), "Alpha text.\n").unwrap();
        fs::write(vault.path().join("Beta.md"), "Beta text.\n").unwrap();
        let session = VaultSession::open(vault.path(), data.path(), |_| {}).unwrap();
        session.wait_for_index_barrier().unwrap();
        Fixture {
            vault,
            _data: data,
            session,
        }
    }

    fn paths(looks: &NoteLooks) -> Vec<(&str, &str)> {
        looks
            .notes
            .iter()
            .map(|(path, look)| (path.as_str(), look.as_str()))
            .collect()
    }

    #[test]
    fn a_look_stays_out_of_the_note_and_follows_a_rename() {
        let Fixture { vault, session, .. } = &fixture();
        session
            .change_look(LookTarget::Note, "plain", &[set("font-size", "18px")])
            .unwrap();
        let looks = session.set_note_look(&["Alpha.md"], Some("plain")).unwrap();
        assert_eq!(paths(&looks), [("Alpha.md", "plain")]);
        assert_eq!(looks.looks[0].name, "plain");
        assert_eq!(
            fs::read_to_string(vault.path().join("Alpha.md")).unwrap(),
            "Alpha text.\n"
        );
        assert!(!session.app_property("Alpha.md", "look").unwrap().present);

        session.rename("Alpha.md", "Moved/Gamma.md").unwrap();
        session.wait_for_index_barrier().unwrap();
        assert_eq!(
            paths(&session.note_looks().unwrap()),
            [("Moved/Gamma.md", "plain")]
        );
        let looks = session.set_note_look(&["Moved/Gamma.md"], None).unwrap();
        assert!(looks.notes.is_empty());
        assert_eq!(looks.looks.len(), 1, "the look itself stays");
    }

    #[test]
    fn a_note_with_only_a_look_is_asked_about_when_it_is_moved_outside_the_app() {
        let Fixture { vault, session, .. } = &fixture();
        session.set_note_look(&["Alpha.md"], Some("plain")).unwrap();
        fs::rename(
            vault.path().join("Alpha.md"),
            vault.path().join("Elsewhere.md"),
        )
        .unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        let looks = session.note_looks().unwrap();
        let asked = session
            .note_identity_reviews()
            .unwrap()
            .iter()
            .any(|review| review.candidate_paths == ["Elsewhere.md"]);
        assert!(
            asked || paths(&looks) == [("Elsewhere.md", "plain")],
            "the look is neither carried over nor asked about: {looks:?}"
        );
    }

    #[test]
    fn a_look_can_be_taken_from_every_note_and_out_of_the_file() {
        let Fixture { vault, session, .. } = &fixture();
        let sheet = vault.path().join(STYLESHEET_PATH);
        fs::create_dir_all(sheet.parent().unwrap()).unwrap();
        fs::write(&sheet, ".mine { color: red; }\n").unwrap();
        session
            .change_look(LookTarget::Note, "plain", &[set("color", "red")])
            .unwrap();
        let both = ["Alpha.md", "Beta.md"];
        assert_eq!(
            session
                .set_note_look(&both, Some("plain"))
                .unwrap()
                .notes
                .len(),
            2
        );
        session.set_note_look(&both, None).unwrap();
        let gone = LookChange {
            property: "color".into(),
            value: None,
        };
        assert_eq!(
            session
                .change_look(LookTarget::Note, "plain", &[gone])
                .unwrap(),
            NoteLooks::default()
        );
        assert_eq!(
            fs::read_to_string(&sheet).unwrap(),
            ".mine { color: red; }\n"
        );
    }

    #[test]
    fn only_a_note_can_have_a_look() {
        let Fixture { vault, session, .. } = &fixture();
        fs::write(vault.path().join("picture.png"), "x").unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        for path in ["picture.png", "Missing.md", "../outside.md"] {
            assert!(
                session.set_note_look(&[path], Some("plain")).is_err(),
                "{path}"
            );
        }
        assert!(
            session
                .set_note_look(&["Alpha.md"], Some("Not a tag"))
                .is_err()
        );
    }
}
