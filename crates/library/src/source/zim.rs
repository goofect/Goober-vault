//! Store layer: a ZIM file as a reference work, read in place.

use std::cell::{OnceCell, RefCell};
use std::collections::HashSet;
use std::path::Path;

use super::zim_file::{Dirent, Target, ZimFile};
use super::{
    ImportedArticle, MAX_ENTRIES, RawDocument, Source, SourceEntry, SourceFormat, SourceMeta,
};
use crate::error::{Error, Result};
use crate::paths;

/// The namespace that holds the articles and images, and the one that describes the work.
const CONTENT: u8 = b'C';
const METADATA: u8 = b'M';

pub struct ZimSource {
    file: RefCell<ZimFile>,
    stem: String,
    /// Read when first asked for: a source is opened once per image shown.
    meta: OnceCell<SourceMeta>,
}

fn is_page(file: &ZimFile, mime: u16) -> bool {
    let kind = file.mime(mime).and_then(|mime| mime.split(';').next());
    matches!(
        kind.map(str::trim),
        Some("text/html" | "application/xhtml+xml")
    )
}

fn not_in_work(key: &str) -> Error {
    Error::InvalidRequest(format!("{key} is not a file in the work"))
}

/// The entry at `path`, after its redirects.
fn lookup(file: &mut ZimFile, namespace: u8, path: &str) -> Result<Dirent> {
    let entry = file
        .find(namespace, path)?
        .ok_or_else(|| not_in_work(path))?;
    file.resolve(entry)
}

fn bytes_of(file: &mut ZimFile, entry: &Dirent) -> Result<Vec<u8>> {
    match entry.target {
        Target::Content { cluster, blob, .. } => file.blob(cluster, blob),
        _ => Err(not_in_work(&entry.path)),
    }
}

fn page_of(file: &mut ZimFile, entry: &Dirent) -> Result<String> {
    match entry.target {
        Target::Content { mime, .. } if is_page(file, mime) => {
            let bytes = bytes_of(file, entry)?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        }
        _ => Err(not_in_work(&entry.path)),
    }
}

fn article_id(path: &str) -> String {
    paths::article_id("", &paths::normalize(path).unwrap_or_default())
}

fn read_meta(file: &mut ZimFile, stem: &str) -> SourceMeta {
    let mut text = |name: &str| {
        let entry = lookup(file, METADATA, name).ok()?;
        let bytes = bytes_of(file, &entry).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        super::first_line(&text)
    };
    SourceMeta {
        name: text("Title").unwrap_or_else(|| stem.to_string()),
        license: text("License"),
        attribution: text("Creator"),
        source_url: text("Source")
            .filter(|url| url.starts_with("http://") || url.starts_with("https://")),
        language: text("Language"),
        categories: Vec::new(),
    }
}

impl ZimSource {
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            file: RefCell::new(ZimFile::open(path)?),
            stem: path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
            meta: OnceCell::new(),
        })
    }

    /// Articles in cluster order, so each indexing pass decompresses a cluster once, then the
    /// redirects. More than `limit` of them is refused.
    fn entries_up_to(&mut self, limit: usize, hash: bool) -> Result<Vec<SourceEntry>> {
        let file = self.file.get_mut();
        let hash = if hash {
            file.identity()?
        } else {
            String::new()
        };
        let mut articles = Vec::new();
        let mut redirects = Vec::new();
        let mut readable = HashSet::new();
        for index in 0..file.entry_count() {
            let entry = file.dirent(index)?;
            if entry.namespace != CONTENT
                || entry.path.contains('\u{fffd}')
                || paths::normalize(&entry.path).is_none()
            {
                continue;
            }
            match entry.target {
                Target::Content {
                    mime,
                    cluster,
                    blob,
                } if is_page(file, mime) => {
                    // Refused now, when the work is added, rather than skipped entry by entry.
                    if readable.insert(cluster) {
                        file.check_cluster(cluster)?;
                    }
                    articles.push((cluster, blob, entry.path));
                }
                Target::Redirect(target) if target < file.entry_count() => {
                    let leads_to_page = match file.dirent(target)?.target {
                        Target::Content { mime, .. } => is_page(file, mime),
                        Target::Redirect(_) => true,
                        Target::Other => false,
                    };
                    if leads_to_page {
                        redirects.push(entry.path);
                    }
                }
                _ => {}
            }
            if articles.len() + redirects.len() > limit {
                return Err(Error::LimitExceeded(format!(
                    "the ZIM file holds more than {limit} articles and redirects"
                )));
            }
        }
        articles.sort();
        Ok(articles
            .into_iter()
            .map(|(_, _, path)| path)
            .chain(redirects)
            .map(|key| SourceEntry {
                key,
                hash: hash.clone(),
                size: 0,
            })
            .collect())
    }
}

impl Source for ZimSource {
    fn format(&self) -> SourceFormat {
        SourceFormat::Zim
    }

    fn meta(&self) -> &SourceMeta {
        self.meta
            .get_or_init(|| read_meta(&mut self.file.borrow_mut(), &self.stem))
    }

    fn entries(&mut self, hash: bool) -> Result<Vec<SourceEntry>> {
        self.entries_up_to(MAX_ENTRIES, hash)
    }

    fn read_article(&mut self, key: &str) -> Result<ImportedArticle> {
        let file = self.file.get_mut();
        let entry = file.find(CONTENT, key)?.ok_or_else(|| not_in_work(key))?;
        if let Target::Redirect(_) = entry.target {
            let title = entry.title.clone();
            let target = file.resolve(entry)?;
            return match target.target {
                Target::Content { mime, .. } if is_page(file, mime) => Ok(ImportedArticle {
                    article_id: article_id(key),
                    title,
                    redirect_to: Some(article_id(&target.path)),
                    ..ImportedArticle::default()
                }),
                _ => Err(not_in_work(key)),
            };
        }
        let html = page_of(file, &entry)?;
        Ok(super::article_from_html(
            &html,
            article_id(key),
            paths::parent(key),
            "",
            &entry.title,
            |path| paths::image_type(path).is_none(),
        ))
    }

    fn read_document(&mut self, key: &str) -> Result<RawDocument> {
        let file = self.file.get_mut();
        let entry = lookup(file, CONTENT, key)?;
        Ok(RawDocument {
            html: page_of(file, &entry)?,
            dir: paths::parent(&entry.path).to_string(),
            id_root: String::new(),
        })
    }

    fn read_asset(&mut self, path: &str) -> Result<Vec<u8>> {
        let file = self.file.get_mut();
        let entry = lookup(file, CONTENT, path)?;
        bytes_of(file, &entry)
    }

    fn source_hash(&mut self) -> Result<String> {
        self.file.get_mut().identity()
    }
}

#[cfg(test)]
mod tests {
    use super::super::OutgoingLink;
    use super::super::zim_file::writer::ZimWriter;
    use super::*;

    fn open(writer: ZimWriter) -> (tempfile::TempDir, ZimSource) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work.zim");
        std::fs::write(&path, writer.build()).unwrap();
        let source = ZimSource::open(&path).unwrap();
        (dir, source)
    }

    fn keys(entries: Vec<SourceEntry>) -> Vec<String> {
        entries.into_iter().map(|entry| entry.key).collect()
    }

    #[test]
    fn links_keep_extensionless_colon_and_encoded_paths() {
        let body = r#"<a href="./Delta">d</a><a href="./Alpha:_Beta">c</a>
            <a href="./Caf%C3%A9">e</a><a href="./_assets_/pic.png">i</a>
            <a href="https://example.org/">far</a>"#;
        let (_dir, mut source) = open(ZimWriter::new().html("Alpha", "Alpha", 0, body));
        let links = source.read_article("Alpha").unwrap().outgoing_links;
        let expected = ["Delta", "Alpha:_Beta", "Caf\u{e9}"];
        assert_eq!(
            links,
            expected.map(|id| OutgoingLink::Article(id.to_string()))
        );
    }

    #[test]
    fn entries_follow_cluster_order_and_skip_dead_redirects() {
        let (_dir, mut source) = open(
            ZimWriter::new()
                .html("Alpha", "Alpha", 1, "a")
                .html("Zulu", "Zulu", 0, "z")
                .file(b'C', "pic.png", "image/png", 0, b"png")
                .redirect("Also_alpha", "Also alpha", "Alpha")
                .redirect("Picture", "Picture", "pic.png")
                .redirect("Gone", "Gone", "Missing"),
        );
        assert_eq!(
            keys(source.entries(false).unwrap()),
            ["Zulu", "Alpha", "Also_alpha"]
        );
        let entry = source.read_article("Also_alpha").unwrap();
        assert_eq!(entry.redirect_to.as_deref(), Some("Alpha"));
    }

    #[test]
    fn too_many_entries_are_refused() {
        let (_dir, mut source) = open(
            ZimWriter::new()
                .html("Alpha", "Alpha", 0, "a")
                .html("Delta", "Delta", 0, "d"),
        );
        let error = source.entries_up_to(1, false).unwrap_err();
        assert_eq!(error.code(), "source_limit_exceeded", "{error}");
    }

    #[test]
    fn invalid_utf8_html_is_still_read() {
        let (_dir, mut source) = open(ZimWriter::new().file(
            b'C',
            "Alpha",
            "text/html",
            0,
            b"<h1>Alpha</h1><p>\xff</p>",
        ));
        assert_eq!(source.read_article("Alpha").unwrap().title, "Alpha");
    }
}
