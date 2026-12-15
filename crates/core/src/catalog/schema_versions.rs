//! Catalog: schema blobs, working files, adoption and versions.

use super::*;

/// The current leaf versions, replayed in causal (Lamport) order: each version replaces
/// the heads it cites as parents. Replay, not "versions nobody cites", because a version
/// may repeat a known hash: restoring older content, or keeping one branch, must make that
/// hash the head again even though earlier versions already cite it.
pub(super) fn schema_heads_from(events: &[CatalogEvent], schema_id: &str) -> Vec<String> {
    let mut heads = BTreeSet::<String>::new();
    for event in events
        .iter()
        .filter(|event| event.entity == schema_id && event.kind == "schema.version")
    {
        let Some(hash) = event.payload.get("hash").and_then(Value::as_str) else {
            continue;
        };
        if let Some(items) = event.payload.get("parents").and_then(Value::as_array) {
            for parent in items.iter().filter_map(Value::as_str) {
                heads.remove(parent);
            }
        }
        heads.insert(hash.to_string());
    }
    heads.into_iter().collect()
}

pub(super) fn active_schema_hash_from(events: &[CatalogEvent], schema_id: &str) -> Option<String> {
    schema_heads_from(events, schema_id).into_iter().min()
}

pub(super) fn hash_fingerprint_part(hasher: &mut blake3::Hasher, value: &str) {
    hasher.update(&(value.len() as u64).to_le_bytes());
    hasher.update(value.as_bytes());
}

impl Catalog {
    /// Stores the immutable blob for these bytes and returns its hash.
    pub(super) fn store_schema_blob(&self, bytes: &[u8]) -> Result<String> {
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        let hash = blake3::hash(bytes).to_hex().to_string();
        let dir = ensure_vault_dir(&self.vault_root, Path::new(".notes-app/schemas/.versions"))?;
        let path = dir.join(format!("{hash}.json"));
        if !path.exists() {
            write_new_atomic(&path, bytes).map_err(|e| io_error(&path, e))?;
        } else {
            let existing = fs::read(&path).map_err(|e| io_error(&path, e))?;
            if blake3::hash(&existing).to_hex().as_str() != hash {
                return Err(Error::Catalog("schema version hash mismatch".into()));
            }
        }
        Ok(hash)
    }

    pub(crate) fn schema_ids(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.kind == "schema.version")
            .map(|event| event.entity.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(crate) fn schema_version_bytes(&self, hash: &str) -> Result<Vec<u8>> {
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(Error::Catalog("schema version hash is invalid".into()));
        }
        let dir = checked_vault_dir(&self.vault_root, Path::new(".notes-app/schemas/.versions"))?
            .ok_or_else(|| Error::Catalog("schema version is missing".into()))?;
        let path = dir.join(format!("{hash}.json"));
        let metadata = fs::symlink_metadata(&path).map_err(|error| io_error(&path, error))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(Error::Catalog(
                "schema version is not a regular file".into(),
            ));
        }
        let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
        if blake3::hash(&bytes).to_hex().as_str() != hash {
            return Err(Error::Catalog("schema version hash mismatch".into()));
        }
        Ok(bytes)
    }

    pub(crate) fn working_schema_files(&self) -> Result<Vec<WorkingSchemaFile>> {
        let Some(dir) = checked_vault_dir(&self.vault_root, Path::new(".notes-app/schemas"))?
        else {
            return Ok(Vec::new());
        };
        let entries = fs::read_dir(&dir).map_err(|error| io_error(&dir, error))?;
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| io_error(&dir, error))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|error| io_error(&path, error))?;
            if kind.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                paths.push(path);
            }
        }
        paths.sort();
        paths
            .into_iter()
            .map(|path| {
                let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
                let schema_id = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|value| value.get("$id").and_then(Value::as_str).map(str::to_owned))
                    .or_else(|| {
                        path.file_stem()
                            .and_then(|stem| stem.to_str())
                            .map(|stem| stem.strip_suffix(".schema").unwrap_or(stem).to_owned())
                    })
                    .unwrap_or_else(|| "schema".into());
                let relative = path
                    .strip_prefix(&self.vault_root)
                    .map_err(|_| Error::Catalog("schema working file escaped the vault".into()))?;
                Ok(WorkingSchemaFile {
                    schema_id,
                    path: relative.to_string_lossy().replace('\\', "/"),
                    hash: blake3::hash(&bytes).to_hex().to_string(),
                    bytes,
                })
            })
            .collect()
    }

    pub(crate) fn adopt_schema_active_file(
        &self,
        schema_id: &str,
        expected_active_hash: &str,
        relative_path: &str,
        expected_working_hash: Option<&str>,
    ) -> Result<bool> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        if active_schema_hash_from(&self.events.lock().unwrap(), schema_id).as_deref()
            != Some(expected_active_hash)
        {
            return Ok(false);
        }
        let bytes = self.schema_version_bytes(expected_active_hash)?;
        self.replace_working_schema_file_locked(relative_path, expected_working_hash, &bytes)
    }

    pub(super) fn replace_working_schema_file_locked(
        &self,
        relative_path: &str,
        expected_hash: Option<&str>,
        bytes: &[u8],
    ) -> Result<bool> {
        use std::path::Component;
        if self.read_only {
            return Err(Error::ReadOnly);
        }

        let path = Path::new(relative_path);
        let components = path.components().collect::<Vec<_>>();
        let [
            Component::Normal(app_dir),
            Component::Normal(schemas_dir),
            Component::Normal(file),
        ] = components.as_slice()
        else {
            return Err(Error::Catalog("schema path is invalid".into()));
        };
        if *app_dir != std::ffi::OsStr::new(".notes-app")
            || *schemas_dir != std::ffi::OsStr::new("schemas")
            || Path::new(file).extension().and_then(|ext| ext.to_str()) != Some("json")
        {
            return Err(Error::Catalog("schema path is invalid".into()));
        }
        let dir = ensure_vault_dir(&self.vault_root, Path::new(".notes-app/schemas"))?;
        let path = dir.join(file);
        let current = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                return Err(Error::Catalog(
                    "schema working file must be a regular file".into(),
                ));
            }
            Ok(_) => Some(fs::read(&path).map_err(|error| io_error(&path, error))?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(io_error(&path, error)),
        };
        let current_hash = current
            .as_deref()
            .map(|contents| blake3::hash(contents).to_hex().to_string());
        if current_hash.as_deref() != expected_hash {
            return Ok(false);
        }
        match current {
            Some(_) => replace_file(&path, bytes).map_err(|error| io_error(&path, error))?,
            None => match write_new_atomic(&path, bytes) {
                Ok(()) => return Ok(true),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
                Err(error) => return Err(io_error(&path, error)),
            },
        }
        Ok(true)
    }

    pub fn store_schema_version(
        &self,
        schema_id: &str,
        bytes: &[u8],
        parents: &[String],
    ) -> Result<String> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let hash = self.store_schema_blob(bytes)?;
        let known = self.events.lock().unwrap().iter().any(|event| {
            event.kind == "schema.version"
                && event.entity == schema_id
                && event.payload.get("hash").and_then(Value::as_str) == Some(hash.as_str())
        });
        if !known {
            // A hand edit descends from the head this device knows (the active one), not
            // only from versions this device wrote itself, so an edit made after syncing
            // someone else's version is a child of it and not a competing branch.
            let inferred = if parents.is_empty() {
                active_schema_hash_from(&self.events.lock().unwrap(), schema_id)
                    .into_iter()
                    .collect()
            } else {
                parents.to_vec()
            };
            self.append(
                "schema.version",
                schema_id,
                serde_json::json!({"hash":hash,"parents":inferred}),
            )?;
        }
        Ok(hash)
    }

    /// Records the person's choice of one version as the resolution of every current head.
    /// Unlike an observed edit this works when the chosen content is already known (one of
    /// the branches, or an older version restored by hand): the event repeats its hash with
    /// every head as a parent. The cited heads must be the complete current set, otherwise
    /// nothing is written and the current heads come back.
    pub fn resolve_schema_version(
        &self,
        schema_id: &str,
        bytes: &[u8],
        cited_heads: &[String],
    ) -> Result<SchemaResolution> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let current = schema_heads_from(&self.events.lock().unwrap(), schema_id);
        let mut cited = cited_heads.to_vec();
        cited.sort();
        cited.dedup();
        if current != cited {
            return Ok(SchemaResolution::StaleHeads { heads: current });
        }
        let hash = self.store_schema_blob(bytes)?;
        if current != [hash.clone()] {
            self.append(
                "schema.version",
                schema_id,
                serde_json::json!({"hash":hash,"parents":current}),
            )?;
        }
        Ok(SchemaResolution::Resolved { hash })
    }

    /// Records each working schema file as a version. Returns the IDs that more than one
    /// file declares: their files are skipped, because one lineage cannot follow two files.
    pub fn observe_schema_versions(&self) -> Result<Vec<String>> {
        let Some(dir) = checked_vault_dir(&self.vault_root, Path::new(".notes-app/schemas"))?
        else {
            return Ok(Vec::new());
        };
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_error(&dir, e)),
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| io_error(&dir, e))?;
            let path = entry.path();
            if entry.file_type().map_err(|e| io_error(&path, e))?.is_file()
                && path.extension().and_then(|s| s.to_str()) == Some("json")
            {
                files.push(path);
            }
        }
        files.sort();
        let mut versions = Vec::new();
        for path in files {
            let bytes = fs::read(&path).map_err(|e| io_error(&path, e))?;
            let id = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| v.get("$id").and_then(Value::as_str).map(str::to_string))
                .or_else(|| {
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| s.strip_suffix(".schema").unwrap_or(s).to_string())
                })
                .unwrap_or_else(|| "schema".into());
            versions.push((id, bytes));
        }
        let mut counts = BTreeMap::<&str, usize>::new();
        for (id, _) in &versions {
            *counts.entry(id).or_default() += 1;
        }
        let duplicated = counts
            .iter()
            .filter(|(_, count)| **count > 1)
            .map(|(id, _)| id.to_string())
            .collect::<Vec<_>>();
        if self.read_only {
            return Ok(duplicated);
        }
        for (id, bytes) in &versions {
            if !duplicated.contains(id) {
                self.store_schema_version(id, bytes, &[])?;
            }
        }
        Ok(duplicated)
    }

    /// The lexicographically smallest content hash among the known leaf versions.
    pub fn active_schema_hash(&self, schema_id: &str) -> Option<String> {
        active_schema_hash_from(&self.events.lock().unwrap(), schema_id)
    }

    /// Every known leaf version of a schema. More than one means concurrent branches that
    /// no version has resolved yet.
    pub fn schema_heads(&self, schema_id: &str) -> Vec<String> {
        schema_heads_from(&self.events.lock().unwrap(), schema_id)
    }

    /// The device state in the store folder that holds the index. The app and the CLI
    /// must agree on it, or one machine appears in the catalog as two devices.
    pub fn device_state_path_for(index_path: &Path) -> PathBuf {
        index_path.with_file_name("device.json")
    }
}
