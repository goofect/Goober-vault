//! Reading, saving and making theme files for the theme editor (REQ-WRK-55).

use super::*;
use crate::theme::{ThemeDocument, copy_bytes, empty_bytes, read_document, rewrite, theme_bytes};

/// A stylesheet larger than this is not copied with its theme; it would not load either.
const MAX_COPIED_CSS_BYTES: u64 = 256 * 1024;
/// `themes/free-form.css` is the vault's own, so no theme may take that name.
const RESERVED_IDS: [&str; 1] = ["free-form"];

impl VaultSession {
    /// A theme's content as its file writes it.
    pub fn read_theme(&self, id: &str) -> Result<ThemeDocument> {
        read_document(&self.theme_file(id)?, id).map_err(Error::InvalidQuery)
    }

    /// Writes `after` over the theme that read as `before`. A file that changed since is left
    /// alone, and so is one the theme reader would refuse afterwards.
    pub fn save_theme(&self, before: &ThemeDocument, after: &ThemeDocument) -> Result<()> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let root = &self.shared.root;
        let current = self.theme_file(&before.id)?;
        let stale =
            || Error::StalePlan(format!("theme '{}' changed since it was read", before.name));
        if read_document(&current, &before.id).map_err(|_| stale())? != *before {
            return Err(stale());
        }
        let next = rewrite(&current, before, after).map_err(Error::InvalidQuery)?;
        if next == current {
            return Ok(());
        }
        let path = crate::catalog::ensure_vault_dir(root, Path::new(".notes-app/themes"))?
            .join(format!("{}.tokens.json", before.id));
        let hash = blake3::hash(&current).to_hex().to_string();
        if crate::note::write_atomic_in_root(&path, root, &next, &hash)
            .map_err(|source| crate::note::write_error(&path, source))?
            .is_some()
        {
            return Err(stale());
        }
        Ok(())
    }

    /// Copies a picture or video the person chose into the vault's backgrounds and returns
    /// its name there (REQ-WRK-66).
    pub fn import_backdrop(&self, source: &Path) -> Result<String> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        crate::theme::backdrop::import(&self.shared.root, source)
    }

    /// The bytes of one of the vault's backgrounds.
    pub fn backdrop(&self, name: &str) -> Result<Vec<u8>> {
        crate::theme::backdrop::read(&self.shared.root, name)
    }

    /// A new theme named `name`: empty, or a copy of another with its stylesheet. It never
    /// replaces a file.
    pub fn create_theme(&self, name: &str, copy_of: Option<&str>) -> Result<ThemeDocument> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        self.create_theme_locked(name, copy_of)
    }

    /// A copy of a layout's theme named `name`, and its id. None when there is no such theme
    /// to copy. The caller holds the save lock.
    pub(crate) fn copy_design_theme(&self, id: &str, name: &str) -> Result<Option<String>> {
        match self.theme_file(id) {
            Ok(_) => Ok(Some(self.create_theme_locked(name, Some(id))?.id)),
            Err(Error::StalePlan(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn create_theme_locked(&self, name: &str, copy_of: Option<&str>) -> Result<ThemeDocument> {
        let name = name.trim();
        if name.is_empty() || name.len() > 128 {
            return Err(Error::InvalidQuery(
                "A theme needs a short, non-empty name.".into(),
            ));
        }
        let directory =
            crate::catalog::ensure_vault_dir(&self.shared.root, Path::new(".notes-app/themes"))?;
        let stem = theme_stem(name);
        let taken = |id: &str| {
            RESERVED_IDS.contains(&id)
                || [format!("{id}.tokens.json"), format!("{id}.css")]
                    .iter()
                    .any(|file| fs::symlink_metadata(directory.join(file)).is_ok())
        };
        let id = std::iter::once(stem.clone())
            .chain((2..1000).map(|number| format!("{stem}-{number}")))
            .find(|id| !taken(id))
            .ok_or_else(|| Error::InvalidQuery("Too many themes have that name.".into()))?;
        let bytes = match copy_of {
            Some(source) => copy_bytes(&self.theme_file(source)?, &id, name),
            None => empty_bytes(&id, name),
        }
        .map_err(Error::InvalidQuery)?;
        if let Some(source) = copy_of {
            let css = directory.join(format!("{source}.css"));
            let plain_file = fs::symlink_metadata(&css)
                .is_ok_and(|found| found.is_file() && found.len() <= MAX_COPIED_CSS_BYTES);
            if plain_file {
                let target = directory.join(format!("{id}.css"));
                fs::read(&css)
                    .and_then(|css| crate::catalog::write_new_atomic(&target, &css))
                    .map_err(|source| crate::note::write_error(&target, source))?;
            }
        }
        let path = directory.join(format!("{id}.tokens.json"));
        crate::catalog::write_new_atomic(&path, &bytes)
            .map_err(|source| crate::note::write_error(&path, source))?;
        read_document(&bytes, &id).map_err(Error::InvalidQuery)
    }

    fn theme_file(&self, id: &str) -> Result<Vec<u8>> {
        theme_bytes(&self.shared.root.join(".notes-app/themes"), id)
            .map_err(Error::InvalidQuery)?
            .ok_or_else(|| Error::StalePlan(format!("theme '{id}' is missing")))
    }
}

/// A file name made from a theme's name.
fn theme_stem(name: &str) -> String {
    let mut stem = String::new();
    for character in name.chars().flat_map(char::to_lowercase) {
        if character.is_ascii_alphanumeric() {
            stem.push(character);
        } else if !stem.is_empty() && !stem.ends_with('-') {
            stem.push('-');
        }
        if stem.len() >= 64 {
            break;
        }
    }
    let stem = stem.trim_end_matches('-');
    if stem.is_empty() {
        "theme".into()
    } else {
        stem.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        vault: tempfile::TempDir,
        _data: tempfile::TempDir,
        session: VaultSession,
    }

    fn fixture() -> Fixture {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(vault.path(), data.path(), |_| {}).unwrap();
        Fixture {
            vault,
            _data: data,
            session,
        }
    }

    impl Fixture {
        fn path(&self, file: &str) -> PathBuf {
            self.vault.path().join(".notes-app/themes").join(file)
        }

        fn write(&self, file: &str, text: &str) {
            fs::create_dir_all(self.path("")).unwrap();
            fs::write(self.path(file), text).unwrap();
        }

        fn text(&self, file: &str) -> String {
            fs::read_to_string(self.path(file)).unwrap()
        }
    }

    const ALPHA: &str = "\u{feff}{\r\n  \"name\": \"Alpha\",\r\n  \"id\": \"alpha\",\r\n  \"tokens\": { \"--radius\": \"4px\", \"--blur\": \"2px\" }\r\n}\r\n";

    #[test]
    fn a_saved_theme_changes_only_what_was_edited() {
        let fixture = fixture();
        fixture.write("alpha.tokens.json", ALPHA);
        let before = fixture.session.read_theme("alpha").unwrap();
        let mut after = before.clone();
        after.tokens.insert("--radius".into(), "9px".into());
        after.tokens.remove("--blur");
        after.tokens.insert("--frame-gap".into(), "8px".into());

        fixture.session.save_theme(&before, &after).unwrap();

        assert_eq!(
            fixture.text("alpha.tokens.json"),
            "\u{feff}{\r\n  \"name\": \"Alpha\",\r\n  \"id\": \"alpha\",\r\n  \"tokens\": {\r\n    \"--radius\": \"9px\",\r\n    \"--frame-gap\": \"8px\"\r\n  }\r\n}\r\n"
        );
        assert_eq!(fixture.session.read_theme("alpha").unwrap(), after);
    }

    #[test]
    fn a_theme_save_is_refused_when_the_file_changed_or_a_value_is_wrong() {
        let fixture = fixture();
        fixture.write("alpha.tokens.json", ALPHA);
        let before = fixture.session.read_theme("alpha").unwrap();
        for (token, value) in [
            ("--radius", "999px"),
            ("--paint-window", "url(https://example.invalid/a.png)"),
            ("--unknown", "1px"),
        ] {
            let mut after = before.clone();
            after.tokens.insert(token.into(), value.into());
            assert!(
                fixture.session.save_theme(&before, &after).is_err(),
                "{token}"
            );
            assert_eq!(fixture.text("alpha.tokens.json"), ALPHA);
        }

        let elsewhere = ALPHA.replace("4px", "5px");
        fixture.write("alpha.tokens.json", &elsewhere);
        let mut after = before.clone();
        after.tokens.insert("--radius".into(), "9px".into());
        assert!(matches!(
            fixture.session.save_theme(&before, &after),
            Err(Error::StalePlan(_))
        ));
        assert_eq!(fixture.text("alpha.tokens.json"), elsewhere);
    }

    #[test]
    fn a_new_theme_is_empty_or_a_copy_and_never_replaces_a_file() {
        let fixture = fixture();
        let first = fixture.session.create_theme("My Theme!", None).unwrap();
        assert_eq!(first.id, "my-theme");
        assert!(first.tokens.is_empty() && first.dark == Some(Default::default()));

        // A light page with no dark one of its own is readable only because dark has its own.
        let mut after = first.clone();
        after
            .tokens
            .insert("--surface-canvas".into(), "#fdf1ee".into());
        fixture.session.save_theme(&first, &after).unwrap();
        let loaded = crate::theme::load_theme(&fixture.path(""), Some("my-theme"));
        assert_eq!(loaded.theme_id.as_deref(), Some("my-theme"));
        assert!(loaded.diagnostics.is_empty());

        let second = fixture.session.create_theme("My Theme!", None).unwrap();
        assert_eq!(second.id, "my-theme-2");

        fixture.write("alpha.tokens.json", ALPHA);
        fixture.write("alpha.css", ".note { color: #333 }\n");
        let copy = fixture.session.create_theme("Beta", Some("alpha")).unwrap();
        assert_eq!((copy.id.as_str(), copy.name.as_str()), ("beta", "Beta"));
        assert_eq!(copy.tokens["--radius"], "4px");
        assert_eq!(fixture.text("beta.css"), ".note { color: #333 }\n");
        assert_eq!(fixture.text("alpha.tokens.json"), ALPHA);

        assert_eq!(
            fixture.session.create_theme("Free form", None).unwrap().id,
            "free-form-2"
        );
    }

    #[test]
    fn a_preview_draws_what_a_save_would() {
        let mut document = ThemeDocument {
            id: "alpha".into(),
            name: "Alpha".into(),
            tokens: [("--radius".to_string(), "6px".to_string())].into(),
            dark: None,
        };
        let drawn = crate::theme::preview_theme(&document).unwrap();
        assert_eq!(drawn.css_variables["--radius"], "6px");
        document.tokens.insert("--radius".into(), "wide".into());
        assert!(crate::theme::preview_theme(&document).is_err());
    }
}
