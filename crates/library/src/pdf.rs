//! Service layer: converting a PDF into a ZIM work, one article per page, text only.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use pdf_extract::{Document, PlainTextOutput, output_doc_page};

use crate::error::{Error, Result};
use crate::source::read_limited;
use crate::source::zim_write::{self, Page};

/// The largest PDF converted, and the most pages one may have.
const MAX_PDF_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PAGES: usize = 10_000;
/// The most text all pages together may give.
const MAX_TEXT_BYTES: usize = 256 * 1024 * 1024;

fn unreadable() -> Error {
    Error::Malformed("this PDF could not be read".into())
}

/// The text of each page; an unreadable page is empty. The PDF is untrusted, and the parser
/// panics on some damaged files.
fn page_texts(bytes: &[u8]) -> Result<Vec<String>> {
    let document = catch_unwind(|| {
        let mut document = Document::load_mem(bytes).ok()?;
        if document.is_encrypted() {
            // Many PDFs are encrypted with no password, only to restrict editing.
            document.decrypt("").ok()?;
        }
        Some(document)
    })
    .ok()
    .flatten()
    .ok_or_else(unreadable)?;
    let pages =
        catch_unwind(AssertUnwindSafe(|| document.get_pages().len())).map_err(|_| unreadable())?;
    if pages > MAX_PAGES {
        return Err(Error::LimitExceeded(format!(
            "the PDF has more than {MAX_PAGES} pages"
        )));
    }
    let mut texts = Vec::with_capacity(pages);
    let mut total = 0;
    for number in 1..=pages as u32 {
        let text = catch_unwind(AssertUnwindSafe(|| {
            let mut text = String::new();
            let mut output = PlainTextOutput::new(&mut text);
            output_doc_page(&document, &mut output, number)
                .ok()
                .map(|()| text)
        }))
        .ok()
        .flatten()
        .unwrap_or_default();
        total += text.len();
        if total > MAX_TEXT_BYTES {
            return Err(Error::LimitExceeded("the PDF holds too much text".into()));
        }
        texts.push(text);
    }
    Ok(texts)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn document_html(title: &str, body: &str) -> String {
    let title = escape(title);
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{title}</title></head>\
         <body><h1>{title}</h1>{body}</body></html>"
    )
}

fn pages_of(name: &str, texts: &[String]) -> Vec<Page> {
    let path = |number: usize| format!("page-{number:06}");
    let mut contents = String::from("<ul>");
    for number in 1..=texts.len() {
        contents.push_str(&format!(
            "<li><a href=\"./{}\">Page {number}</a></li>",
            path(number)
        ));
    }
    contents.push_str("</ul>");
    let index = Page {
        path: "index".into(),
        title: name.into(),
        html: document_html(name, &contents),
    };
    let pages = texts.iter().enumerate().map(|(at, text)| {
        let number = at + 1;
        let title = format!("{name}, page {number}");
        let mut body = String::new();
        for paragraph in text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
            body.push_str(&format!("<p>{}</p>", escape(paragraph)));
        }
        for (label, other) in [("Previous page", number - 1), ("Next page", number + 1)] {
            if (1..=texts.len()).contains(&other) {
                body.push_str(&format!("<p><a href=\"./{}\">{label}</a></p>", path(other)));
            }
        }
        Page {
            path: path(number),
            html: document_html(&title, &body),
            title,
        }
    });
    std::iter::once(index).chain(pages).collect()
}

/// Creates `<name>.zim` beside the PDF, or the next free `<name> N.zim`. Nothing is ever
/// overwritten.
fn create_beside(pdf: &Path, name: &str) -> Result<(PathBuf, File)> {
    for number in 1..=100 {
        let file_name = match number {
            1 => format!("{name}.zim"),
            number => format!("{name} {number}.zim"),
        };
        let path = pdf.with_file_name(file_name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(Error::io(&path)(error)),
        }
    }
    Err(Error::InvalidRequest(format!(
        "there are already too many ZIM files named after {name}"
    )))
}

/// Converts the text of a PDF into a ZIM file beside it, one article per page, and returns
/// its path. Images and layout are not kept; scanned pages have no text to take.
pub fn convert_pdf(pdf: &Path) -> Result<PathBuf> {
    let file = File::open(pdf).map_err(Error::io(pdf))?;
    let bytes = read_limited(file, MAX_PDF_BYTES, "the PDF")?;
    let texts = page_texts(&bytes)?;
    if texts.iter().all(|text| text.trim().is_empty()) {
        return Err(Error::UnsupportedSource(
            "this PDF has no text to take; scanned pages need OCR first".into(),
        ));
    }
    let name = pdf
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "PDF".into());
    let description = format!("Text of the PDF {name}");
    let zim = zim_write::write(
        &pages_of(&name, &texts),
        &[
            ("Description", &description),
            ("Language", "und"),
            ("Title", &name),
        ],
    )
    .map_err(Error::io(pdf))?;
    let (path, mut out) = create_beside(pdf, &name)?;
    if let Err(error) = out.write_all(&zim).and_then(|()| out.sync_all()) {
        // Ours: it did not exist a moment ago.
        let _ = std::fs::remove_file(&path);
        return Err(Error::io(&path)(error));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use md5::Digest;

    use super::*;
    use crate::source;

    /// A minimal PDF with one line of Helvetica text per page.
    fn pdf(pages: &[&str]) -> Vec<u8> {
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            String::new(),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_string(),
        ];
        let mut kids = String::new();
        for text in pages {
            let page = objects.len() + 1;
            kids.push_str(&format!("{page} 0 R "));
            objects.push(format!(
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]\
                 /Resources<</Font<</F1 3 0 R>>>>/Contents {} 0 R>>",
                page + 1
            ));
            let stream = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
            objects.push(format!(
                "<</Length {}>>\nstream\n{stream}\nendstream",
                stream.len()
            ));
        }
        objects[1] = format!("<</Type/Pages/Kids[{kids}]/Count {}>>", pages.len());
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        out.extend(
            format!(
                "trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF",
                objects.len() + 1
            )
            .bytes(),
        );
        out
    }

    fn write(bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Notes on Alpha.pdf");
        std::fs::write(&path, bytes).unwrap();
        (dir, path)
    }

    #[test]
    fn each_page_becomes_an_article_the_reader_opens() {
        let (_dir, path) = write(&pdf(&["Alpha begins here", "Delta <b>follows</b> & ends"]));
        let out = convert_pdf(&path).unwrap();
        assert_eq!(out, path.with_extension("zim"));
        let mut work = source::open(&out).unwrap();
        assert_eq!(work.meta().name, "Notes on Alpha");
        let keys: Vec<String> = work
            .entries(false)
            .unwrap()
            .into_iter()
            .map(|entry| entry.key)
            .collect();
        assert_eq!(keys, ["index", "page-000001", "page-000002"]);
        let first = work.read_article("page-000001").unwrap();
        assert_eq!(first.title, "Notes on Alpha, page 1");
        assert!(first.body_text.contains("Alpha begins here"), "{first:?}");
        let second = work.read_article("page-000002").unwrap();
        // Text that looks like markup stays text.
        assert!(second.body_text.contains("<b>follows</b> &"), "{second:?}");
    }

    #[test]
    fn the_file_is_complete_for_other_readers() {
        let (_dir, path) = write(&pdf(&["Alpha"]));
        let bytes = std::fs::read(convert_pdf(&path).unwrap()).unwrap();
        let number = |at: usize, len: usize| {
            let mut wide = [0; 8];
            wide[..len].copy_from_slice(&bytes[at..at + len]);
            u64::from_le_bytes(wide)
        };
        let (entries, checksum) = (number(24, 4), number(72, 8) as usize);
        assert_eq!(
            &bytes[checksum..],
            md5::Md5::digest(&bytes[..checksum]).as_slice()
        );
        // Every entry is listed once by title, and the main page is one of them.
        let titles = number(40, 8) as usize;
        let mut listed: Vec<u64> = (0..entries)
            .map(|index| number(titles + index as usize * 4, 4))
            .collect();
        listed.sort();
        assert_eq!(listed, (0..entries).collect::<Vec<_>>());
        assert!(number(64, 4) < entries);
    }

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let (_dir, path) = write(&pdf(&["Alpha"]));
        let taken = path.with_extension("zim");
        std::fs::write(&taken, "mine").unwrap();
        let out = convert_pdf(&path).unwrap();
        assert_eq!(out.file_name().unwrap(), "Notes on Alpha 2.zim");
        assert_eq!(std::fs::read_to_string(&taken).unwrap(), "mine");
    }

    #[test]
    fn what_cannot_be_converted_is_refused_and_nothing_is_written() {
        for (bytes, code) in [
            (pdf(&["", ""]), "unsupported_source"),
            (b"not a pdf".to_vec(), "malformed_source"),
        ] {
            let (_dir, path) = write(&bytes);
            assert_eq!(convert_pdf(&path).unwrap_err().code(), code);
            assert!(!path.with_extension("zim").exists());
        }
    }
}
