//! Settings Obsidian keeps in a vault's `.obsidian/` folder that change how notes read.
//! Read only: the app never writes there.

use std::collections::BTreeMap;
use std::path::Path;

/// Property types from `.obsidian/types.json` (`text`, `multitext`, `number`, `checkbox`,
/// `date`, `datetime`, `tags`, `aliases`), keyed by property name. Obsidian's built-in
/// types for `tags`, `aliases` and `cssclasses` are included when the file does not name
/// them. A missing or unreadable file gives only those.
pub fn property_types(root: &Path) -> BTreeMap<String, String> {
    let mut types: BTreeMap<String, String> = [
        ("tags", "tags"),
        ("aliases", "aliases"),
        ("cssclasses", "multitext"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let Some(config) = config_dir(root) else {
        return types;
    };
    let Ok(text) = std::fs::read_to_string(config.join("types.json")) else {
        return types;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return types;
    };
    if let Some(map) = json.get("types").and_then(|t| t.as_object()) {
        for (key, kind) in map {
            if let Some(kind) = kind.as_str() {
                types.insert(key.clone(), kind.to_owned());
            }
        }
    }
    types
}

/// The vault's `.obsidian` folder: in the folder opened, or, when a parent of the vault
/// was opened, in its only subfolder that has one.
pub fn config_dir(root: &Path) -> Option<std::path::PathBuf> {
    let own = root.join(".obsidian");
    if own.is_dir() {
        return Some(own);
    }
    let mut found = std::fs::read_dir(root)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path().join(".obsidian"))
        .filter(|p| p.is_dir());
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_types_and_keeps_builtins() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".obsidian")).unwrap();
        std::fs::write(
            dir.path().join(".obsidian/types.json"),
            r#"{"types":{"status":"multitext","due":"date","tags":"tags"}}"#,
        )
        .unwrap();
        let t = property_types(dir.path());
        assert_eq!(t["status"], "multitext");
        assert_eq!(t["due"], "date");
        assert_eq!(t["aliases"], "aliases");
        assert_eq!(property_types(&dir.path().join("missing"))["tags"], "tags");

        // A parent of the vault opened: its one subfolder with settings is used.
        let parent = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(parent.path().join("Vault/.obsidian")).unwrap();
        std::fs::write(
            parent.path().join("Vault/.obsidian/types.json"),
            r#"{"types":{"domain":"multitext"}}"#,
        )
        .unwrap();
        assert_eq!(property_types(parent.path())["domain"], "multitext");
    }
}
