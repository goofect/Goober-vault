//! The layout and theme a folder names for a device that has not chosen (REQ-WRK-58):
//! `.notes-app/layouts.json` and `.notes-app/themes/bindings.json`.

use super::*;
use crate::ordered_json::OrderedValue;

/// What the readers of both files take. A larger file is not one of them.
const MAX_BYTES: u64 = 4096;
const BOM: &[u8] = b"\xef\xbb\xbf";

impl VaultSession {
    /// Names the layout this folder opens in.
    pub fn set_folder_layout(&self, id: &str) -> Result<()> {
        if !crate::layouts::LayoutRegistry::load(&self.shared.root)
            .layouts
            .iter()
            .any(|layout| layout.spec.id == id)
        {
            return Err(Error::StalePlan(format!("layout '{id}' is missing")));
        }
        self.set_default(".notes-app", "layouts.json", id)
    }

    /// Names the theme this folder is drawn with.
    pub fn set_folder_theme(&self, id: &str) -> Result<()> {
        if !crate::theme::list_themes(&self.shared.root.join(".notes-app/themes"))
            .iter()
            .any(|theme| theme.id == id)
        {
            return Err(Error::StalePlan(format!("theme '{id}' cannot be loaded")));
        }
        self.set_default(".notes-app/themes", "bindings.json", id)
    }

    /// Sets `default` in one of the two files. Its other members and a byte order mark are
    /// kept, and a file that is not a JSON object is left as it is.
    fn set_default(&self, directory: &str, file: &str, id: &str) -> Result<()> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let root = &self.shared.root;
        let path = crate::catalog::ensure_vault_dir(root, Path::new(directory))?.join(file);
        let refused =
            || Error::InvalidQuery(format!("{file} cannot be read, so it was left as it is."));
        let current = match fs::symlink_metadata(&path) {
            Ok(found) if found.is_file() && found.len() <= MAX_BYTES => {
                Some(fs::read(&path).map_err(|_| refused())?)
            }
            Ok(_) => return Err(refused()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(refused()),
        };
        let marked = current
            .as_deref()
            .is_some_and(|bytes| bytes.starts_with(BOM));
        let mut value = match &current {
            Some(bytes) => {
                serde_json::from_slice(bytes.strip_prefix(BOM).unwrap_or(bytes.as_slice()))
                    .map_err(|_| refused())?
            }
            None => OrderedValue::Object(Vec::new()),
        };
        value
            .insert("default", OrderedValue::String(id.into()))
            .map_err(|_| refused())?;
        let mut next = if marked { BOM.to_vec() } else { Vec::new() };
        let mut text = serde_json::to_string_pretty(&value).map_err(|_| refused())?;
        text.push('\n');
        // A file with CRLF line endings keeps them.
        if current
            .as_deref()
            .is_some_and(|bytes| bytes.windows(2).any(|pair| pair == b"\r\n"))
        {
            text = text.replace('\n', "\r\n");
        }
        next.extend(text.into_bytes());
        let wrote = |source| crate::note::write_error(&path, source);
        match current {
            None => crate::catalog::write_new_atomic(&path, &next).map_err(wrote),
            Some(before) => {
                let hash = blake3::hash(&before).to_hex().to_string();
                match crate::note::write_atomic_in_root(&path, root, &next, &hash).map_err(wrote)? {
                    None => Ok(()),
                    Some(_) => Err(Error::StalePlan(format!(
                        "{file} changed since it was read"
                    ))),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, tempfile::TempDir, VaultSession) {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        for (file, text) in [
            (
                "layouts/alpha.json",
                r#"{ "format": 2, "id": "alpha", "root": { "tabs": [{ "kind": "editor" }] } }"#,
            ),
            (
                "themes/alpha.tokens.json",
                r#"{ "id": "alpha", "name": "Alpha", "tokens": {} }"#,
            ),
        ] {
            let path = vault.path().join(".notes-app").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let session = VaultSession::open(vault.path(), data.path(), |_| {}).unwrap();
        (vault, data, session)
    }

    #[test]
    fn a_folder_names_its_layout_and_theme_and_keeps_what_else_the_file_holds() {
        let (vault, _data, session) = fixture();
        let app = vault.path().join(".notes-app");

        session.set_folder_layout("alpha").unwrap();
        session.set_folder_theme("alpha").unwrap();
        for file in ["layouts.json", "themes/bindings.json"] {
            assert_eq!(
                fs::read_to_string(app.join(file)).unwrap(),
                "{\n  \"default\": \"alpha\"\n}\n"
            );
        }
        assert_eq!(
            crate::layouts::LayoutRegistry::load(vault.path())
                .default
                .as_deref(),
            Some("alpha")
        );
        let drawn = crate::theme::load_theme(&app.join("themes"), None);
        assert_eq!(drawn.theme_id.as_deref(), Some("alpha"));

        fs::write(
            app.join("layouts.json"),
            "\u{feff}{ \"note\": 1, \"default\": \"beta\" }",
        )
        .unwrap();
        session.set_folder_layout("alpha").unwrap();
        assert_eq!(
            fs::read_to_string(app.join("layouts.json")).unwrap(),
            "\u{feff}{\n  \"note\": 1,\n  \"default\": \"alpha\"\n}\n"
        );
    }

    #[test]
    fn a_folder_default_is_refused_for_what_is_not_there_and_leaves_a_broken_file() {
        let (vault, _data, session) = fixture();
        let file = vault.path().join(".notes-app/layouts.json");

        assert!(session.set_folder_layout("beta").is_err());
        assert!(session.set_folder_theme("beta").is_err());
        assert!(!file.exists());

        fs::write(&file, "{ broken").unwrap();
        assert!(session.set_folder_layout("alpha").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ broken");
    }
}
