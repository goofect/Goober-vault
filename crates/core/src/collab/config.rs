//! Which notes are co-edited. Collaboration is opt-in per vault or folder (W7), declared
//! in the synced `.notes-app/collab.json`, so every device agrees. A missing file means
//! no note is shared. A file that cannot be read or does not match the shape below also
//! shares nothing and reports why: an unreadable opt-in never turns collaboration on.
//!
//! ```json
//! { "vault": false, "folders": ["Shared", "Team/Plans"] }
//! ```

use std::path::Path;

use serde::Deserialize;

pub const COLLAB_CONFIG_PATH: &str = ".notes-app/collab.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    #[serde(default)]
    vault: bool,
    #[serde(default)]
    folders: Vec<String>,
}

/// The declared opt-in. The default shares nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollabConfig {
    vault: bool,
    folders: Vec<String>,
}

impl CollabConfig {
    /// Reads the declaration. The error names what is wrong; the config is then empty.
    pub fn load(root: &Path) -> (CollabConfig, Option<String>) {
        let bytes = match std::fs::read(root.join(COLLAB_CONFIG_PATH)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return (CollabConfig::default(), None);
            }
            Err(error) => {
                return (
                    CollabConfig::default(),
                    Some(format!("{COLLAB_CONFIG_PATH} could not be read: {error}")),
                );
            }
        };
        match Self::parse(&bytes) {
            Ok(config) => (config, None),
            Err(message) => (CollabConfig::default(), Some(message)),
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<CollabConfig, String> {
        let file: ConfigFile = serde_json::from_slice(crate::source_offset::without_bom(bytes))
            .map_err(|error| format!("{COLLAB_CONFIG_PATH} is not valid: {error}"))?;
        let mut folders = Vec::new();
        for folder in file.folders {
            let trimmed = folder.trim_matches('/');
            if trimmed.is_empty()
                || trimmed.contains('\\')
                || trimmed
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..")
            {
                return Err(format!(
                    "{COLLAB_CONFIG_PATH}: \"{folder}\" is not a vault-relative folder; use \"vault\": true to share the whole vault"
                ));
            }
            folders.push(trimmed.to_string());
        }
        Ok(CollabConfig {
            vault: file.vault,
            folders,
        })
    }

    /// Whether the note at this vault-relative path is co-edited.
    pub fn covers(&self, path: &str) -> bool {
        if path.starts_with(".notes-app/") {
            return false;
        }
        self.vault
            || self.folders.iter().any(|folder| {
                path.len() > folder.len()
                    && path.starts_with(folder.as_str())
                    && path.as_bytes()[folder.len()] == b'/'
            })
    }
}
