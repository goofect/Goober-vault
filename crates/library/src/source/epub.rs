//! Store layer: an EPUB file, read in place from its zip archive.
//!
//! The archive is untrusted. Its central directory is checked before anything is read:
//! entry count, total expanded size, and each entry's expansion ratio. Each read is cut
//! at a byte limit whatever the directory declares, and entry names are normalized so a
//! name that leaves the archive root is never used.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use super::{
    ImportedArticle, MAX_ARCHIVE_BYTES, MAX_ENTRIES, MAX_ENTRY_BYTES, RawDocument, Source,
    SourceEntry, SourceFormat, SourceMeta, check_ratio, read_limited,
};
use crate::error::{Error, Result};
use crate::paths;

const MAX_XML_BYTES: u64 = 8 * 1024 * 1024;

pub struct EpubSource {
    path: PathBuf,
    archive: zip::ZipArchive<File>,
    meta: SourceMeta,
    /// The package (OPF) folder; article IDs are relative to it.
    opf_dir: String,
    /// Spine documents, as normalized archive paths, in reading order.
    spine: Vec<String>,
    /// Table-of-contents labels per archive path, in order.
    toc: HashMap<String, Vec<String>>,
    toc_seen: std::collections::HashSet<(String, String)>,
    /// Archive paths in the directory, normalized, to their index.
    names: HashMap<String, usize>,
}

fn malformed(what: impl std::fmt::Display) -> Error {
    Error::Malformed(what.to_string())
}

fn attribute(element: &BytesStart<'_>, name: &str) -> Option<String> {
    element
        .attributes()
        .flatten()
        .find(|attribute| attribute.key.local_name().as_ref() == name)
        .and_then(|attribute| {
            attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .ok()
                .map(|value| value.trim().to_string())
        })
}

fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

/// Walks an XML document, handing each element start and each text run (with the local
/// names of its open elements) to `visit`.
fn walk_xml(xml: &str, mut visit: impl FnMut(XmlItem<'_>)) -> Result<()> {
    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut stack: Vec<String> = Vec::new();
    loop {
        match reader.read_event().map_err(malformed)? {
            Event::Start(element) => {
                visit(XmlItem::Start(&element));
                stack.push(element.local_name().as_ref().to_string());
            }
            Event::Empty(element) => visit(XmlItem::Start(&element)),
            Event::End(_) => {
                stack.pop();
            }
            Event::Text(text) => visit(XmlItem::Text(&text.xml10_content(), &stack)),
            Event::CData(data) => {
                visit(XmlItem::Text(&data.xml10_content(), &stack));
            }
            Event::GeneralRef(reference) => {
                if let Some(c) = entity(&reference.xml10_content()) {
                    visit(XmlItem::Text(&c.to_string(), &stack));
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
        if stack.len() > 256 {
            return Err(malformed("the XML nests too deeply"));
        }
    }
}

enum XmlItem<'a> {
    Start(&'a BytesStart<'a>),
    Text(&'a str, &'a [String]),
}

#[derive(Default)]
struct Package {
    meta: SourceMeta,
    /// id -> (href, media type, properties)
    manifest: HashMap<String, (String, String, String)>,
    spine: Vec<String>,
    toc_id: Option<String>,
}

fn parse_package(xml: &str) -> Result<Package> {
    let mut package = Package::default();
    let mut subjects = Vec::new();
    let mut texts: HashMap<&'static str, String> = HashMap::new();
    walk_xml(xml, |item| match item {
        XmlItem::Start(element) => match element.local_name().as_ref() {
            "item" => {
                if let (Some(id), Some(href)) =
                    (attribute(element, "id"), attribute(element, "href"))
                {
                    package.manifest.insert(
                        id,
                        (
                            href,
                            attribute(element, "media-type").unwrap_or_default(),
                            attribute(element, "properties").unwrap_or_default(),
                        ),
                    );
                }
            }
            "spine" => package.toc_id = attribute(element, "toc"),
            "itemref" => {
                if attribute(element, "linear").as_deref() != Some("no")
                    && let Some(id) = attribute(element, "idref")
                {
                    package.spine.push(id);
                }
            }
            _ => {}
        },
        XmlItem::Text(text, stack) => {
            let Some(parent) = stack.last() else { return };
            if !stack.iter().any(|name| name.as_str() == "metadata") {
                return;
            }
            let key = match parent.as_str() {
                "title" => "title",
                "creator" => "creator",
                "rights" => "rights",
                "language" => "language",
                "source" => "source",
                "identifier" => "identifier",
                "subject" => {
                    subjects.push(text.trim().to_string());
                    return;
                }
                _ => return,
            };
            texts.entry(key).or_default().push_str(text);
        }
    })?;
    let text = |key: &str| {
        texts
            .get(key)
            .map(|value| value.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|value| !value.is_empty())
    };
    let url = |value: Option<String>| {
        value.filter(|value| value.starts_with("http://") || value.starts_with("https://"))
    };
    package.meta = SourceMeta {
        name: text("title").unwrap_or_default(),
        license: text("rights"),
        attribution: text("creator"),
        source_url: url(text("source")).or_else(|| url(text("identifier"))),
        language: text("language"),
        categories: subjects
            .into_iter()
            .filter(|subject| !subject.is_empty())
            .collect(),
    };
    Ok(package)
}

impl EpubSource {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).map_err(Error::io(path))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|error| malformed(format!("not an EPUB: {error}")))?;
        if archive.len() > MAX_ENTRIES {
            return Err(Error::LimitExceeded(format!(
                "the archive lists more than {MAX_ENTRIES} entries"
            )));
        }
        let mut names = HashMap::new();
        let mut total: u64 = 0;
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).map_err(malformed)?;
            let Ok(name) = entry.name().map(|name| name.into_owned()) else {
                continue;
            };
            check_ratio(&name, entry.compressed_size(), entry.size())?;
            total = total.saturating_add(entry.size());
            if total > MAX_ARCHIVE_BYTES {
                return Err(Error::LimitExceeded(format!(
                    "the archive expands to more than {} GiB",
                    MAX_ARCHIVE_BYTES / 1024 / 1024 / 1024
                )));
            }
            // A name that leaves the root, or is absolute, is never looked up.
            if entry.is_dir() || entry.enclosed_name().is_none() {
                continue;
            }
            if let Some(normalized) = paths::normalize(&name) {
                names.entry(normalized).or_insert(index);
            }
        }
        let mut source = Self {
            path: path.to_path_buf(),
            archive,
            meta: SourceMeta::default(),
            opf_dir: String::new(),
            spine: Vec::new(),
            toc: HashMap::new(),
            toc_seen: Default::default(),
            names,
        };
        source.load_package()?;
        Ok(source)
    }

    fn read_entry(&mut self, name: &str, limit: u64) -> Result<Vec<u8>> {
        let normalized = paths::normalize(name)
            .ok_or_else(|| Error::InvalidRequest(format!("{name} is not a path in the work")))?;
        let index = *self
            .names
            .get(&normalized)
            .ok_or_else(|| Error::InvalidRequest(format!("{normalized} is not in the archive")))?;
        let entry = self.archive.by_index(index).map_err(malformed)?;
        read_limited(entry, limit, &normalized)
    }

    fn read_text(&mut self, name: &str, limit: u64) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.read_entry(name, limit)?).into_owned())
    }

    fn load_package(&mut self) -> Result<()> {
        let container = self.read_text("META-INF/container.xml", MAX_XML_BYTES)?;
        let mut rootfile = None;
        walk_xml(&container, |item| {
            if let XmlItem::Start(element) = item
                && element.local_name().as_ref() == "rootfile"
                && rootfile.is_none()
            {
                rootfile = attribute(element, "full-path");
            }
        })?;
        let rootfile = rootfile
            .and_then(|path| paths::normalize(&path))
            .ok_or_else(|| malformed("the container names no package file"))?;
        self.opf_dir = paths::parent(&rootfile).to_string();
        let package = parse_package(&self.read_text(&rootfile, MAX_XML_BYTES)?)?;
        let resolve = |href: &str| paths::resolve(&self.opf_dir, href);

        self.spine = package
            .spine
            .iter()
            .filter_map(|id| package.manifest.get(id))
            .filter(|(_, media, _)| {
                media.is_empty() || media == "application/xhtml+xml" || media == "text/html"
            })
            .filter_map(|(href, _, _)| resolve(href))
            .collect();
        let mut seen = std::collections::HashSet::new();
        self.spine.retain(|path| seen.insert(path.clone()));

        let nav = package
            .manifest
            .values()
            .find(|(_, _, properties)| properties.split_whitespace().any(|p| p == "nav"))
            .and_then(|(href, _, _)| resolve(href));
        let ncx = package
            .toc_id
            .as_ref()
            .and_then(|id| package.manifest.get(id))
            .or_else(|| {
                package
                    .manifest
                    .values()
                    .find(|(_, media, _)| media == "application/x-dtbncx+xml")
            })
            .and_then(|(href, _, _)| resolve(href));
        let mut meta = package.meta;
        if meta.name.is_empty() {
            meta.name = self
                .path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("EPUB")
                .to_string();
        }
        self.meta = meta;
        if let Some(nav) = nav {
            self.load_nav(&nav)?;
        }
        if self.toc.is_empty()
            && let Some(ncx) = ncx
        {
            self.load_ncx(&ncx)?;
        }
        Ok(())
    }

    fn add_toc(&mut self, dir: &str, href: &str, label: &str) {
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        if label.is_empty() {
            return;
        }
        if let Some(path) = paths::resolve(dir, href)
            && self.toc_seen.insert((path.clone(), label.clone()))
        {
            self.toc.entry(path).or_default().push(label);
        }
    }

    fn load_nav(&mut self, nav: &str) -> Result<()> {
        let Ok(html) = self.read_text(nav, MAX_XML_BYTES) else {
            return Ok(());
        };
        let dir = paths::parent(nav).to_string();
        for (href, label) in crate::html::extract(&html).anchors {
            self.add_toc(&dir, &href, &label);
        }
        Ok(())
    }

    fn load_ncx(&mut self, ncx: &str) -> Result<()> {
        let Ok(xml) = self.read_text(ncx, MAX_XML_BYTES) else {
            return Ok(());
        };
        let dir = paths::parent(ncx).to_string();
        let mut points: Vec<(String, String)> = Vec::new();
        let mut label = String::new();
        walk_xml(&xml, |item| match item {
            XmlItem::Start(element) => match element.local_name().as_ref() {
                "navPoint" => label.clear(),
                "content" => {
                    if let Some(src) = attribute(element, "src") {
                        points.push((src, std::mem::take(&mut label)));
                    }
                }
                _ => {}
            },
            XmlItem::Text(text, stack) => {
                if stack.last().is_some_and(|name| name.as_str() == "text")
                    && stack.iter().any(|name| name.as_str() == "navLabel")
                {
                    label.push_str(text);
                }
            }
        })?;
        for (src, label) in points {
            self.add_toc(&dir, &src, &label);
        }
        Ok(())
    }
}

impl Source for EpubSource {
    fn format(&self) -> SourceFormat {
        SourceFormat::Epub
    }

    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn entries(&mut self, _hash: bool) -> Result<Vec<SourceEntry>> {
        let mut entries = Vec::with_capacity(self.spine.len());
        for key in self.spine.clone() {
            let Some(&index) = self.names.get(&key) else {
                continue;
            };
            let entry = self.archive.by_index_raw(index).map_err(malformed)?;
            // The directory's CRC and size change with the entry's bytes; hashing them
            // avoids expanding the archive just to list it.
            let mut hasher = blake3::Hasher::new();
            hasher.update(key.as_bytes());
            hasher.update(&entry.crc32().to_le_bytes());
            hasher.update(&entry.size().to_le_bytes());
            entries.push(SourceEntry {
                key,
                hash: hasher.finalize().to_hex().to_string(),
                size: entry.size(),
            });
        }
        Ok(entries)
    }

    fn read_article(&mut self, key: &str) -> Result<ImportedArticle> {
        let html = self.read_text(key, MAX_ENTRY_BYTES)?;
        let dir = paths::parent(key).to_string();
        let mut article = super::article_from_html(
            &html,
            paths::article_id(&self.opf_dir, key),
            &dir,
            &self.opf_dir,
            paths::stem(key),
            false,
        );
        // The table of contents names articles better than headings do; further labels
        // that point into the same document become aliases.
        if let Some(labels) = self.toc.get(key) {
            let mut labels = labels.iter();
            if let Some(first) = labels.next() {
                if first != &article.title {
                    article
                        .aliases
                        .push(std::mem::replace(&mut article.title, first.clone()));
                }
                article.aliases.extend(labels.cloned());
            }
        }
        article.aliases.retain(|alias| alias != &article.title);
        article
            .categories
            .extend(self.meta.categories.iter().cloned());
        if article.license.is_none() {
            article.license = self.meta.license.clone();
        }
        article.source_url = self.meta.source_url.clone();
        Ok(article)
    }

    fn read_document(&mut self, key: &str) -> Result<RawDocument> {
        Ok(RawDocument {
            html: self.read_text(key, MAX_ENTRY_BYTES)?,
            dir: paths::parent(key).to_string(),
            id_root: self.opf_dir.clone(),
            exact_names: false,
        })
    }

    fn read_asset(&mut self, path: &str) -> Result<Vec<u8>> {
        if paths::image_type(path).is_none() {
            return Err(Error::InvalidRequest(format!("{path} is not an image")));
        }
        self.read_entry(path, MAX_ENTRY_BYTES)
    }

    fn source_hash(&mut self) -> Result<String> {
        let file = File::open(&self.path).map_err(Error::io(&self.path))?;
        let mut hasher = blake3::Hasher::new();
        hasher.update_reader(file).map_err(Error::io(&self.path))?;
        Ok(hasher.finalize().to_hex().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_metadata_and_spine_are_read() {
        let package = parse_package(
            r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
            <metadata><dc:title>Reference &amp; One</dc:title><dc:rights>Public domain</dc:rights>
            <dc:subject>group</dc:subject><dc:source>https://example.org/one</dc:source></metadata>
            <manifest><item id="a" href="Text/a.xhtml" media-type="application/xhtml+xml"/>
            <item id="n" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest>
            <spine toc="ncx"><itemref idref="a"/><itemref idref="n" linear="no"/></spine></package>"#,
        )
        .unwrap();
        assert_eq!(package.meta.name, "Reference & One");
        assert_eq!(package.meta.license.as_deref(), Some("Public domain"));
        assert_eq!(package.meta.categories, ["group"]);
        assert_eq!(
            package.meta.source_url.as_deref(),
            Some("https://example.org/one")
        );
        assert_eq!(package.spine, ["a"]);
        assert_eq!(package.toc_id.as_deref(), Some("ncx"));
    }

    #[test]
    fn character_references_resolve() {
        assert_eq!(entity("#65"), Some('A'));
        assert_eq!(entity("#x3b1"), Some('α'));
        assert_eq!(entity("nbsp"), None);
    }
}
