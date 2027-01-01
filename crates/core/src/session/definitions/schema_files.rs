//! What the Schemas section reads and writes: every schema file of the vault, and the save and
//! delete of one (REQ-PRP-24). Neither ever changes a note.

use super::relations::{naming_files, quotes};
use super::*;

const FOLDER: &str = ".notes-app/schemas";

/// One schema file as the section shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SchemaFile {
    /// The file's name in `.notes-app/schemas/`.
    pub file: String,
    pub id: String,
    /// The file's text. Its key order is the order the inspector shows the fields in.
    pub text: String,
    pub hash: String,
    /// Notes it describes now.
    pub notes: u32,
    /// Other declaration files that name it. They are never changed.
    pub files: Vec<String>,
    /// What is wrong with it.
    pub problems: Vec<String>,
}

fn simple_json_name(file: &str) -> bool {
    file.ends_with(".json") && !file.starts_with('.') && !file.contains(['/', '\\'])
}

/// The ID a file declares, or an error that says why the app cannot use the file.
fn schema_id(file: &str, text: &str) -> Result<String> {
    crate::layouts::check_unique_members(text.as_bytes()).map_err(Error::InvalidQuery)?;
    if !matches!(
        serde_json::from_str::<Value>(text),
        Ok(Value::Object(members)) if members.get("$id").is_none_or(Value::is_string)
    ) {
        return Err(Error::InvalidQuery(
            "A schema is a JSON object, and its $id is text.".into(),
        ));
    }
    crate::metadata::declared_schema_id(text.as_bytes(), Path::new(file))
}

impl VaultSession {
    /// Every schema file of the vault, by ID. Read-only.
    pub fn schema_files(&self) -> Result<Vec<SchemaFile>> {
        let mut notes = self.shared.reader.lock().unwrap().schema_usage()?;
        let mut naming = naming_files(&self.shared.root);
        if let Ok(text) = fs::read_to_string(self.shared.root.join(".notes-app/predicates.json")) {
            naming.push((".notes-app/predicates.json".into(), text));
        }
        let mut files = Vec::new();
        for status in self.schema_status()? {
            let Some(hash) = status.working_hash else {
                continue;
            };
            let path = self.shared.root.join(&status.path);
            let file = status.path[FOLDER.len() + 1..].to_string();
            let bytes = match fs::read(&path) {
                Ok(bytes) => bytes,
                // It went between the two reads.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(source) => return Err(Error::Io { path, source }),
            };
            let text = String::from_utf8_lossy(&bytes);
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
            // Why a file cannot be used is said once, by its name and not its whole path.
            let problems = schema_id(&file, &text)
                .err()
                .map(|error| match error {
                    Error::InvalidQuery(message) | Error::Catalog(message) => message,
                    error => error.to_string(),
                })
                .into_iter()
                .chain(
                    status
                        .diagnostics
                        .into_iter()
                        .filter(|each| each.code != "invalid_schema")
                        .map(|each| each.message),
                )
                .collect();
            files.push(SchemaFile {
                notes: notes.remove(&status.schema_id).unwrap_or_default(),
                files: naming
                    .iter()
                    .filter(|(path, text)| *path != status.path && quotes(text, &status.schema_id))
                    .map(|(path, _)| path.clone())
                    .collect(),
                id: status.schema_id,
                file,
                text,
                hash,
                problems,
            });
        }
        Ok(files)
    }

    /// Writes one schema file. `expected_hash` is the revision the person read, or `None` for a
    /// new file, which never replaces one. A text the app could not use is refused.
    pub fn schema_file_save(
        &self,
        file: &str,
        text: &str,
        expected_hash: Option<&str>,
    ) -> Result<Vec<SchemaFile>> {
        self.writable()?;
        let id = schema_id(file, text)?;
        {
            let _save = self.shared.save_lock.lock().unwrap();
            let (path, previous) = self.read_schema_file(file)?;
            if previous
                .as_deref()
                .map(|bytes| blake3::hash(bytes).to_hex().to_string())
                .as_deref()
                != expected_hash
            {
                return Err(Error::StalePlan(format!(
                    "the schema '{id}' changed since it was read"
                )));
            }
            let relative = format!("{FOLDER}/{file}");
            if self
                .shared
                .catalog
                .working_schema_files()?
                .iter()
                .any(|other| other.schema_id == id && other.path != relative)
            {
                return Err(Error::InvalidQuery(format!(
                    "Another file already declares a schema named '{id}'."
                )));
            }
            match previous {
                None => {
                    if file != format!("{id}.schema.json") || !safe_type_id(&id) {
                        return Err(Error::InvalidQuery(TYPE_NAME_RULE.into()));
                    }
                    let directory =
                        crate::layouts::ensure_app_directory(&self.shared.root, Some("schemas"))?;
                    let what = format!("the schema '{id}'");
                    write_new_file(&path, &directory, &what, text.as_bytes())?;
                }
                Some(previous) => {
                    // Keep the file's line endings and its byte order mark.
                    let mut text = text.replace("\r\n", "\n");
                    if previous.windows(2).any(|pair| pair == b"\r\n") {
                        text = text.replace('\n', "\r\n");
                    }
                    if previous.starts_with(b"\xEF\xBB\xBF") {
                        text.insert(0, '\u{feff}');
                    }
                    let hash = expected_hash.unwrap_or_default();
                    if crate::note::write_atomic(&path, text.as_bytes(), hash)
                        .map_err(|source| crate::note::write_error(&path, source))?
                        .is_some()
                    {
                        return Err(Error::StalePlan(format!(
                            "the schema '{id}' changed while it was being saved"
                        )));
                    }
                }
            }
        }
        // The watcher ignores the app's own writes, so ask for the schema to be read.
        self.enqueue(Job::Reconcile);
        self.schema_files()
    }

    /// Moves one schema file to `.notes-app/schemas/.deleted/`; nothing is removed, and notes and
    /// other declaration files are left as they are.
    pub fn schema_file_delete(&self, file: &str, expected_hash: &str) -> Result<Vec<SchemaFile>> {
        self.writable()?;
        {
            let _save = self.shared.save_lock.lock().unwrap();
            let (path, previous) = self.read_schema_file(file)?;
            if previous.is_none_or(|bytes| blake3::hash(&bytes).to_hex().as_str() != expected_hash)
            {
                return Err(Error::StalePlan(format!(
                    "the schema file '{file}' changed since it was read"
                )));
            }
            move_to_deleted(&path)?;
        }
        self.enqueue(Job::Reconcile);
        self.schema_files()
    }

    /// Where a schema file is, and its bytes when it is there.
    fn read_schema_file(&self, file: &str) -> Result<(PathBuf, Option<Vec<u8>>)> {
        if !simple_json_name(file) {
            return Err(Error::InvalidQuery(
                "A schema file is a .json file in .notes-app/schemas.".into(),
            ));
        }
        // The folder is checked too: a link there could lead out of the vault.
        let known = self.shared.catalog.working_schema_files()?;
        let path = self.shared.root.join(FOLDER).join(file);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if !metadata.is_file() => Err(Error::UnsafePatch(format!(
                "'{file}' is not a regular file, so it was left as it is"
            ))),
            Ok(_) => Ok((
                path,
                known
                    .into_iter()
                    .find(|known| known.path == format!("{FOLDER}/{file}"))
                    .map(|known| known.bytes),
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((path, None)),
            Err(source) => Err(Error::Io { path, source }),
        }
    }
}
