//! Looks for single notes and spaces (REQ-WRK-30, REQ-WRK-59): `looks.json` holds them and
//! the catalog says which note has which.

use super::*;
use crate::free_form::STYLESHEET_PATH;
use crate::looks::{
    BACKUP_PATH, LOOKS_PATH, LookChange, LookTarget, NoteLooks, change_looks, copy_look, looks_css,
    move_blocks, read_looks, read_looks_file, read_stylesheet, themes_named,
};
use std::collections::{BTreeMap, BTreeSet};

impl VaultSession {
    /// Every look, the CSS they make, and the note paths that have one.
    pub fn note_looks(&self) -> Result<NoteLooks> {
        self.shared.catalog.refresh()?;
        let given = self.shared.catalog.note_looks();
        let root = &self.shared.root;
        // A file that cannot be read is reported with the others, and takes nothing down.
        let json = read_looks_file(root).unwrap_or(Some(String::new()));
        let css = read_stylesheet(root).ok().flatten().unwrap_or_default();
        let looks = read_looks(json.as_deref(), &css);
        Ok(NoteLooks {
            css: looks_css(&looks),
            themes: themes_named(root, &looks),
            looks,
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

    /// Changes some properties of one look in `looks.json` as it is now. The first change in
    /// a vault whose looks are blocks of the stylesheet moves them, after copying the file.
    pub fn change_look(
        &self,
        target: LookTarget,
        name: &str,
        changes: &[LookChange],
    ) -> Result<NoteLooks> {
        self.write_look(target, name, changes)?;
        self.note_looks()
    }

    fn write_look(&self, target: LookTarget, name: &str, changes: &[LookChange]) -> Result<()> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        self.rewrite_looks(|json, css| {
            if let Some(reason) = read_looks(json, css)
                .into_iter()
                .find(|look| look.target == target && look.name == name)
                .and_then(|look| look.by_hand)
            {
                return Err(Error::InvalidQuery(format!(
                    "The look \"{name}\" can only be changed in the CSS file: {reason}."
                )));
            }
            let moved = match json {
                Some(_) => None,
                None => move_blocks(css)?,
            };
            let base = json.or(moved.as_ref().map(|(json, _)| json.as_str()));
            change_looks(base, target, name, changes)
        })
    }

    /// Gives each space look among `names` a copy under a free name, and returns old to new.
    /// A look only the stylesheet can change stays shared. The caller holds the save lock.
    pub(crate) fn copy_space_looks(
        &self,
        names: &BTreeSet<String>,
    ) -> Result<BTreeMap<String, String>> {
        let root = &self.shared.root;
        let json = read_looks_file(root)?;
        let css = read_stylesheet(root)?.unwrap_or_default();
        let looks = read_looks(json.as_deref(), &css);
        let mut taken: BTreeSet<String> = looks
            .iter()
            .filter(|look| look.target == LookTarget::Space)
            .map(|look| look.name.clone())
            .chain(names.iter().cloned())
            .collect();
        let mut copies = BTreeMap::new();
        for look in looks {
            if look.target != LookTarget::Space
                || look.by_hand.is_some()
                || !names.contains(&look.name)
            {
                continue;
            }
            let stem = &look.name[..look.name.len().min(28)];
            if let Some(copy) = (2..1000)
                .map(|number| format!("{stem}-{number}"))
                .find(|copy| !taken.contains(copy))
            {
                taken.insert(copy.clone());
                copies.insert(look.name, copy);
            }
        }
        if !copies.is_empty() {
            self.rewrite_looks(|json, css| {
                let mut next = match json {
                    Some(json) => json.to_owned(),
                    None => move_blocks(css)?.map(|(json, _)| json).unwrap_or_default(),
                };
                for (name, copy) in &copies {
                    next = copy_look(&next, LookTarget::Space, name, copy)?;
                }
                Ok(next)
            })?;
        }
        Ok(copies)
    }

    /// Writes what `edit` makes of `looks.json` and the stylesheet. The first write moves the
    /// stylesheet's look blocks out, after copying the file. The caller holds the save lock.
    fn rewrite_looks(&self, edit: impl Fn(Option<&str>, &str) -> Result<String>) -> Result<()> {
        let root = &self.shared.root;
        for _ in 0..3 {
            let json = read_looks_file(root)?;
            let css = read_stylesheet(root)?.unwrap_or_default();
            let next = edit(json.as_deref(), &css)?;
            if json.as_deref() == Some(next.as_str()) {
                return Ok(());
            }
            let moved = match json {
                Some(_) => None,
                None => move_blocks(&css)?,
            };
            let stripped = moved
                .as_ref()
                .map(|(_, rest)| rest.as_str())
                .filter(|rest| *rest != css);
            if stripped.is_some() {
                self.copy_stylesheet(&css)?;
            }
            if !self.replace_file(LOOKS_PATH, json.as_deref(), &next)? {
                continue;
            }
            // Changed meanwhile, the blocks stay. The values in looks.json still win.
            if let Some(rest) = stripped {
                self.replace_file(STYLESHEET_PATH, Some(&css), rest)?;
            }
            return Ok(());
        }
        Err(Error::StalePlan(
            "looks.json keeps changing, so nothing was written".into(),
        ))
    }

    /// Keeps the stylesheet as it was. An earlier copy is left alone.
    fn copy_stylesheet(&self, css: &str) -> Result<()> {
        let path = self.shared.root.join(BACKUP_PATH);
        match crate::catalog::write_new_atomic(&path, css.as_bytes()) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                Err(crate::note::write_error(&path, error))
            }
            _ => Ok(()),
        }
    }

    /// Writes a file that still holds `before`, or one that is still absent. False when it
    /// changed meanwhile.
    fn replace_file(&self, relative: &str, before: Option<&str>, next: &str) -> Result<bool> {
        let root = &self.shared.root;
        let relative = Path::new(relative);
        let parent = relative.parent().unwrap_or(Path::new(""));
        let directory = crate::catalog::ensure_vault_dir(root, parent)?;
        let path = directory.join(relative.file_name().unwrap_or_default());
        match before {
            Some(before) => {
                let hash = blake3::hash(before.as_bytes()).to_hex().to_string();
                crate::note::write_atomic_in_root(&path, root, next.as_bytes(), &hash)
                    .map(|other| other.is_none())
            }
            None => match crate::catalog::write_new_atomic(&path, next.as_bytes()) {
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                made => made.map(|()| true),
            },
        }
        .map_err(|source| crate::note::write_error(&path, source))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(property: &str, value: &str) -> LookChange {
        LookChange {
            property: property.into(),
            value: Some(value.into()),
            dark: false,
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
    fn a_note_takes_a_theme_from_its_look_while_that_theme_loads() {
        let Fixture { vault, session, .. } = &fixture();
        let themes = vault.path().join(".notes-app/themes");
        fs::create_dir_all(&themes).unwrap();
        let file = themes.join("paper.tokens.json");
        let text = r##"{"id":"paper","name":"Paper","tokens":{"--radius":"3px"}}"##;
        fs::write(&file, text).unwrap();
        session
            .change_look(LookTarget::Note, "plain", &[set("theme", "paper")])
            .unwrap();
        let looks = session.set_note_look(&["Alpha.md"], Some("plain")).unwrap();
        assert_eq!(looks.themes.len(), 1);
        assert_eq!(looks.themes[0].css_variables["--radius"], "3px");
        // The name of a theme is not CSS.
        assert!(!looks.css.contains("theme:"), "{}", looks.css);
        assert!(crate::looks::problems(vault.path()).is_empty());

        fs::remove_file(&file).unwrap();
        let looks = session.note_looks().unwrap();
        assert!(looks.themes.is_empty());
        assert_eq!(looks.looks[0].values[0].value, "paper", "the choice stays");
        let found = crate::looks::problems(vault.path());
        assert!(
            found.len() == 1 && found[0].contains("\"paper\""),
            "{found:?}"
        );

        fs::write(&file, text).unwrap();
        assert_eq!(session.note_looks().unwrap().themes.len(), 1);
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
            dark: false,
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

    #[test]
    fn the_first_change_moves_the_blocks_and_keeps_a_copy_of_the_stylesheet() {
        let Fixture { vault, session, .. } = &fixture();
        let sheet = vault.path().join(STYLESHEET_PATH);
        fs::create_dir_all(sheet.parent().unwrap()).unwrap();
        let before = ".mine { color: red; }\n\n/* style-maker:begin look-alpha */\n[data-part=\"editor\"][data-look~=\"alpha\"] {\n  color: red;\n}\n/* style-maker:end look-alpha */\n";
        fs::write(&sheet, before).unwrap();

        // Reading writes nothing, and the look applies although the CSS file is off.
        assert!(session.note_looks().unwrap().css.contains("color: red"));
        assert!(!vault.path().join(LOOKS_PATH).exists());

        let looks = session
            .change_look(LookTarget::Note, "alpha", &[set("font-size", "18px")])
            .unwrap();
        assert_eq!(looks.looks.len(), 1);
        assert_eq!(looks.looks[0].values.len(), 2);
        assert_eq!(
            fs::read_to_string(&sheet).unwrap(),
            ".mine { color: red; }\n"
        );
        assert_eq!(
            fs::read_to_string(vault.path().join(BACKUP_PATH)).unwrap(),
            before
        );
    }

    #[test]
    fn a_broken_looks_file_is_left_as_it_is() {
        let Fixture { vault, session, .. } = &fixture();
        let path = vault.path().join(LOOKS_PATH);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{ broken").unwrap();
        assert!(session.note_looks().unwrap().looks.is_empty());
        assert!(
            session
                .change_look(LookTarget::Note, "alpha", &[set("color", "red")])
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ broken");
    }

    #[test]
    fn a_copied_design_has_its_own_theme_and_space_looks() {
        let Fixture { vault, session, .. } = &fixture();
        let own = |file: &str| vault.path().join(".notes-app").join(file);
        fs::create_dir_all(own("themes")).unwrap();
        fs::create_dir_all(own("layouts")).unwrap();
        fs::write(
            own("themes/alpha.tokens.json"),
            r#"{"name":"Alpha","tokens":{}}"#,
        )
        .unwrap();
        fs::write(own("themes/alpha.css"), ".item { color: red; }").unwrap();
        fs::write(
            own("layouts/main.json"),
            r#"{"format":2,"id":"main","theme":"alpha","root":{"tabs":[],"look":"panel"}}"#,
        )
        .unwrap();
        session
            .change_look(LookTarget::Space, "panel", &[set("color", "#111111")])
            .unwrap();

        let copy = session
            .copy_layout_file(crate::layouts::LayoutCopyRequest {
                source_id: "main".into(),
                new_id: "second".into(),
                name: Some("Second".into()),
            })
            .unwrap();

        assert_eq!(copy.spec.theme.as_deref(), Some("second"));
        assert_eq!(copy.raw["root"]["look"], "panel-2");
        assert_eq!(
            fs::read_to_string(own("themes/second.css")).unwrap(),
            ".item { color: red; }"
        );
        session
            .change_look(LookTarget::Space, "panel-2", &[set("color", "#222222")])
            .unwrap();
        let looks = session.note_looks().unwrap().looks;
        let color = |name: &str| {
            let look = looks.iter().find(|look| look.name == name).unwrap();
            look.values[0].value.clone()
        };
        assert_eq!(color("panel"), "#111111");
        assert_eq!(color("panel-2"), "#222222");
    }
}
