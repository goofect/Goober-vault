//! Store layer: a folder of Markdown or HTML files, read in place.
//!
//! Markdown goes through the core's Comrak parser (INV-PARSE-01): `analyze` for front
//! matter, tags and links, `render_markdown` for the HTML the reader shows. Only the
//! interop keys `aliases` and `tags` are read from front matter (INV-OPEN-01).

use std::fs::File;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{
    ImportedArticle, MAX_ENTRIES, MAX_ENTRY_BYTES, OutgoingLink, RawDocument, Source, SourceEntry,
    SourceFormat, SourceMeta, read_limited,
};
use crate::error::{Error, Result};
use crate::paths;

const LICENSE_FILES: &[&str] = &["LICENSE", "LICENSE.md", "LICENSE.txt", "COPYING"];

pub struct FolderSource {
    root: PathBuf,
    meta: SourceMeta,
}

impl FolderSource {
    pub fn open(path: &Path) -> Result<Self> {
        let root = path.canonicalize().map_err(Error::io(path))?;
        let name = root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Folder")
            .to_string();
        let mut source = Self {
            root,
            meta: SourceMeta {
                name,
                ..SourceMeta::default()
            },
        };
        // Through `file`, which refuses a link that leads out of the work.
        source.meta.license = LICENSE_FILES.iter().find_map(|file| {
            let path = source.file(file).ok()?;
            let bytes = read_limited(File::open(path).ok()?, 64 * 1024, file).ok()?;
            super::first_line(&String::from_utf8_lossy(&bytes))
        });
        Ok(source)
    }

    fn file(&self, key: &str) -> Result<PathBuf> {
        let key = paths::normalize(key)
            .ok_or_else(|| Error::InvalidRequest(format!("{key} is not a path in the work")))?;
        let candidate = self.root.join(&key);
        let resolved = candidate.canonicalize().map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Error::WorkUnavailable(candidate.display().to_string())
            } else {
                Error::Io {
                    path: candidate.clone(),
                    source: error,
                }
            }
        })?;
        // A symlink inside the work may point anywhere; only the work's own files are read.
        if !resolved.starts_with(&self.root) || !resolved.is_file() {
            return Err(Error::InvalidRequest(format!(
                "{key} is not a file in the work"
            )));
        }
        Ok(resolved)
    }

    fn read_text(&self, key: &str) -> Result<String> {
        let path = self.file(key)?;
        let file = File::open(&path).map_err(Error::io(&path))?;
        let bytes = read_limited(file, MAX_ENTRY_BYTES, key)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

fn is_markdown(key: &str) -> bool {
    matches!(paths::extension(key).as_deref(), Some("md" | "markdown"))
}

fn strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(text)) => text
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn markdown_article(text: &str, key: &str) -> ImportedArticle {
    let analysis = notes_core::analyze(text);
    let rendered = notes_core::render_markdown(text);
    let dir = paths::parent(key);
    let mut article = super::article_from_html(
        &rendered.html,
        paths::article_id("", key),
        dir,
        "",
        paths::stem(key),
        paths::is_article_path,
    );
    // Rendered Markdown has no `<title>`: without a heading the file name is the title.
    let front = analysis
        .frontmatter
        .as_ref()
        .and_then(|front| front.value.as_ref());
    article.aliases = strings(front.and_then(|value| value.get("aliases")));
    let mut categories = strings(front.and_then(|value| value.get("tags")));
    categories.extend(analysis.tags.iter().map(|tag| tag.name.clone()));
    categories.sort();
    categories.dedup();
    article.categories = categories;
    article.outgoing_links = analysis
        .links
        .iter()
        .filter_map(|link| {
            if link.wiki {
                let name = link.target.split(['#', '|']).next()?.trim();
                (!name.is_empty()).then(|| OutgoingLink::Title(paths::stem(name).to_string()))
            } else {
                let path = paths::resolve(dir, &link.target)?;
                paths::is_article_path(&path)
                    .then(|| OutgoingLink::Article(paths::article_id("", &path)))
            }
        })
        .collect();
    article
}

impl Source for FolderSource {
    fn format(&self) -> SourceFormat {
        SourceFormat::Folder
    }

    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn entries(&mut self, hash: bool) -> Result<Vec<SourceEntry>> {
        let mut entries = Vec::new();
        let walker = walkdir::WalkDir::new(&self.root)
            .follow_links(false)
            .max_depth(32)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
            });
        for entry in walker {
            // A skipped entry would read as deleted, so an unreadable one fails the listing.
            let entry = entry.map_err(|error| {
                let path = error.path().unwrap_or(&self.root).to_path_buf();
                Error::io(path)(error.into())
            })?;
            if !entry.file_type().is_file() {
                continue;
            }
            let Ok(relative) = entry.path().strip_prefix(&self.root) else {
                continue;
            };
            let Some(key) = relative.to_str().map(|key| key.replace('\\', "/")) else {
                continue;
            };
            if !paths::is_article_path(&key) {
                continue;
            }
            if entries.len() >= MAX_ENTRIES {
                return Err(Error::LimitExceeded(format!(
                    "the folder holds more than {MAX_ENTRIES} articles"
                )));
            }
            let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
            let hash = if hash {
                let mut hasher = blake3::Hasher::new();
                let file = File::open(entry.path()).map_err(Error::io(entry.path()))?;
                hasher
                    .update_reader(file)
                    .map_err(Error::io(entry.path()))?;
                hasher.finalize().to_hex().to_string()
            } else {
                String::new()
            };
            entries.push(SourceEntry { key, hash, size });
        }
        Ok(entries)
    }

    fn read_article(&mut self, key: &str) -> Result<ImportedArticle> {
        let text = self.read_text(key)?;
        let mut article = if is_markdown(key) {
            markdown_article(&text, key)
        } else {
            super::article_from_html(
                &text,
                paths::article_id("", key),
                paths::parent(key),
                "",
                paths::stem(key),
                paths::is_article_path,
            )
        };
        if article.license.is_none() {
            article.license = self.meta.license.clone();
        }
        Ok(article)
    }

    fn read_document(&mut self, key: &str) -> Result<RawDocument> {
        let text = self.read_text(key)?;
        let html = if is_markdown(key) {
            notes_core::render_markdown(&text).html
        } else {
            text
        };
        Ok(RawDocument {
            html,
            dir: paths::parent(key).to_string(),
            id_root: String::new(),
        })
    }

    fn read_asset(&mut self, path: &str) -> Result<Vec<u8>> {
        if paths::image_type(path).is_none() {
            return Err(Error::InvalidRequest(format!("{path} is not an image")));
        }
        let file_path = self.file(path)?;
        let file = File::open(&file_path).map_err(Error::io(&file_path))?;
        read_limited(file, MAX_ENTRY_BYTES, path)
    }

    fn source_hash(&mut self) -> Result<String> {
        let mut hasher = blake3::Hasher::new();
        for entry in self.entries(true)? {
            hasher.update(entry.key.as_bytes());
            hasher.update(&[0]);
            hasher.update(entry.hash.as_bytes());
        }
        Ok(hasher.finalize().to_hex().to_string())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn an_unreadable_folder_fails_the_listing_instead_of_dropping_its_articles() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("a.html"), "<p>a</p>").unwrap();
        let mut source = FolderSource::open(dir.path()).unwrap();
        assert_eq!(source.entries(false).unwrap().len(), 1);
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o000)).unwrap();
        let listed = source.entries(false);
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(listed.is_err());
    }
}
