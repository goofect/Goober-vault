//! Store layer: reading reference works where they are. Each format has a reader that
//! lists its entries and turns one entry into an article record. Sources are opened read
//! only and are never written (E2).

mod epub;
mod folder;
mod zim;
mod zim_file;
pub(crate) mod zim_write;

use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::{Error, Result};

pub use epub::EpubSource;
pub use folder::FolderSource;
pub use zim::ZimSource;

/// The most bytes one article file may hold.
pub const MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
/// The most entries one work may list.
pub const MAX_ENTRIES: usize = 2_000_000;
/// The most bytes an archive may expand to in total.
pub const MAX_ARCHIVE_BYTES: u64 = 16 * 1024 * 1024 * 1024;
/// The largest expansion ratio an archive entry may declare, above `RATIO_FLOOR` bytes.
pub const MAX_RATIO: u64 = 200;
const RATIO_FLOOR: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    /// A folder of Markdown or HTML files.
    Folder,
    Epub,
    Zim,
}

impl SourceFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Epub => "epub",
            Self::Zim => "zim",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "folder" => Some(Self::Folder),
            "epub" => Some(Self::Epub),
            "zim" => Some(Self::Zim),
            _ => None,
        }
    }
}

/// One unit of a source: a file in a folder, a spine document in an EPUB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEntry {
    pub key: String,
    /// Changes whenever the entry's bytes change. Empty when listing without hashes.
    pub hash: String,
    pub size: u64,
}

/// What a source says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceMeta {
    pub name: String,
    pub license: Option<String>,
    pub attribution: Option<String>,
    pub source_url: Option<String>,
    pub language: Option<String>,
    pub categories: Vec<String>,
}

/// A link from an article, resolved as far as the reader can without the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutgoingLink {
    /// A path link, as the target's article ID.
    Article(String),
    /// A wikilink or other link by name, matched against titles and aliases.
    Title(String),
}

/// One article as a source reader produces it (spec section 5). `body_html` is not part
/// of it: the reader reads and sanitizes it on demand, so the index never stores it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportedArticle {
    pub article_id: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub lead: String,
    pub body_text: String,
    pub categories: Vec<String>,
    pub outgoing_links: Vec<OutgoingLink>,
    /// Set when the entry is only a redirect: the article ID it points to. A redirect
    /// becomes an alias of its target, not an article.
    pub redirect_to: Option<String>,
    pub license: Option<String>,
    pub source_url: Option<String>,
}

/// Raw HTML for the reader, with where it sits so its links resolve.
#[derive(Debug, Clone)]
pub struct RawDocument {
    pub html: String,
    pub dir: String,
    pub id_root: String,
    /// Names are used as they are (ZIM), see `paths::link_target`.
    pub exact_names: bool,
}

pub trait Source: Send {
    fn format(&self) -> SourceFormat;
    fn meta(&self) -> &SourceMeta;
    /// Lists the entries. With `hash`, each entry carries a hash of its content.
    fn entries(&mut self, hash: bool) -> Result<Vec<SourceEntry>>;
    fn read_article(&mut self, key: &str) -> Result<ImportedArticle>;
    fn read_document(&mut self, key: &str) -> Result<RawDocument>;
    /// Reads an image inside the work for the reader.
    fn read_asset(&mut self, path: &str) -> Result<Vec<u8>>;
    /// A BLAKE3 hash over the whole source, for change detection.
    fn source_hash(&mut self) -> Result<String>;
}

/// Opens a source read only, choosing the reader by what the path is.
pub fn open(path: &Path) -> Result<Box<dyn Source>> {
    let metadata = std::fs::metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::WorkUnavailable(path.display().to_string())
        } else {
            Error::Io {
                path: path.to_path_buf(),
                source: error,
            }
        }
    })?;
    if metadata.is_dir() {
        return Ok(Box::new(FolderSource::open(path)?));
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("epub") => Ok(Box::new(EpubSource::open(path)?)),
        Some("zim") => Ok(Box::new(ZimSource::open(path)?)),
        Some("pdf") => Err(Error::UnsupportedSource(
            "convert the PDF to a ZIM file first".into(),
        )),
        _ => Err(Error::UnsupportedSource(
            "add a folder of Markdown or HTML files, an EPUB file or a ZIM file".into(),
        )),
    }
}

/// Reads at most `limit` bytes; more is an error, never a partial result.
pub(crate) fn read_limited(
    mut reader: impl std::io::Read,
    limit: u64,
    what: &str,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(&mut reader, limit + 1), &mut bytes)
        .map_err(|error| Error::Malformed(format!("{what}: {error}")))?;
    if bytes.len() as u64 > limit {
        return Err(Error::LimitExceeded(format!(
            "{what} is larger than {} MiB",
            limit / 1024 / 1024
        )));
    }
    Ok(bytes)
}

/// Checks an archive entry's declared sizes against the ratio limit.
pub(crate) fn check_ratio(name: &str, compressed: u64, size: u64) -> Result<()> {
    if size > RATIO_FLOOR && size / compressed.max(1) > MAX_RATIO {
        return Err(Error::LimitExceeded(format!(
            "{name} expands more than {MAX_RATIO} times"
        )));
    }
    Ok(())
}

/// The first line of a short text file, used for licence notes.
pub(crate) fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| crate::normalize::truncate_words(line.trim_start_matches('#').trim(), 200))
}

/// Article fields read from HTML, shared by the HTML-based readers.
pub(crate) fn article_from_html(
    html: &str,
    article_id: String,
    dir: &str,
    id_root: &str,
    fallback_title: &str,
    exact_names: bool,
) -> ImportedArticle {
    let facts = crate::html::extract(html);
    let target = |href: &str| crate::paths::link_target(dir, id_root, href, exact_names);
    let redirect_to = facts.refresh.as_deref().and_then(target).map(|(_, id)| id);
    let title = facts
        .heading
        .clone()
        .or_else(|| facts.title.clone())
        .unwrap_or_else(|| fallback_title.to_string());
    let outgoing_links = facts
        .links
        .iter()
        .filter_map(|href| target(href))
        // A ZIM page has no extension to go by, so anything but an image may be a page.
        .filter(|(path, _)| {
            if exact_names {
                crate::paths::image_type(path).is_none()
            } else {
                crate::paths::is_article_path(path)
            }
        })
        .map(|(_, id)| OutgoingLink::Article(id))
        .collect();
    ImportedArticle {
        article_id,
        title,
        aliases: Vec::new(),
        lead: facts.lead,
        body_text: facts.text,
        categories: facts.keywords,
        outgoing_links,
        redirect_to,
        license: facts.license,
        source_url: None,
    }
}
