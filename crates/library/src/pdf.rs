//! Service layer: converting a PDF into a ZIM work, one article per page, text only.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use pdf_extract::{
    Dictionary, Document, LoadOptions, Object, ObjectId, output_doc, output_doc_page,
};

use crate::error::{Error, Result};
use crate::pdf_figures::{Area, Figures};
use crate::pdf_fonts;
use crate::pdf_text::{FIGURE, FIGURE_END, MARKS, PageText, Placed, join_broken_words};
use crate::source::read_limited;
use crate::source::zim_write::{self, Image, Page};

/// The largest PDF converted, and the most pages one may have.
const MAX_PDF_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_PAGES: usize = 50_000;
/// The most text all pages together may give.
const MAX_TEXT_BYTES: usize = 256 * 1024 * 1024;

fn unreadable() -> Error {
    Error::Malformed("this PDF could not be read".into())
}

/// Drops what text extraction never reads, while loading. A tagged PDF's structure tree can
/// outweigh the rest of the document many times over, and pictures are otherwise read as if
/// they were page content.
fn keep(id: ObjectId, object: &mut Object) -> Option<(ObjectId, Object)> {
    trim(object).then(|| (id, object.clone()))
}

/// Empties a picture, and says whether the object is wanted at all.
fn trim(object: &mut Object) -> bool {
    match object {
        Object::Dictionary(dict)
            if dict.has(b"Nums")
                || (dict.has(b"S") && dict.has(b"P") && (dict.has(b"K") || dict.has(b"Pg")))
                // Name trees, bookmarks, and the notes and links on a page.
                || dict.has(b"Limits")
                || (dict.has(b"Title") && dict.has(b"Parent"))
                || dict.has_type(b"Annot") =>
        {
            return false;
        }
        Object::Dictionary(dict) if dict.has_type(b"Page") => {
            dict.remove(b"Annots");
        }
        // Where a link goes: a page, and how to show it.
        Object::Array(items)
            if items.len() > 1
                && items[0].as_reference().is_ok()
                && matches!(items[1].as_name(), Ok(b"XYZ" | b"Fit" | b"FitH" | b"FitR")) =>
        {
            return false;
        }
        Object::Stream(stream)
            if stream.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image") =>
        {
            stream.set_content(Vec::new());
            stream.dict.remove(b"Filter");
        }
        Object::Stream(stream) if stream.dict.has_type(b"ObjStm") => {
            // This runs before `lopdf` unpacks the stream.
            let _ = stream.decompress();
            if let Some((index, rest)) = without_number_trees(&stream.content, &stream.dict) {
                stream
                    .dict
                    .set("N", (index.split(|&b| b == b' ').count() / 2) as i64);
                stream.dict.set("First", index.len() as i64);
                stream.set_content([index, rest].concat());
            }
        }
        _ => {}
    }
    true
}

/// The index and objects of an object stream without its number trees, or `None` when it
/// has none. A tagged PDF's can hold millions of `null`s, each 120 bytes once parsed.
fn without_number_trees(content: &[u8], dict: &Dictionary) -> Option<(Vec<u8>, Vec<u8>)> {
    if !holds(content, b"/Nums") {
        return None;
    }
    let first = usize::try_from(dict.get(b"First").and_then(Object::as_i64).ok()?).ok()?;
    let numbers: Vec<usize> = std::str::from_utf8(content.get(..first)?)
        .ok()?
        .split_whitespace()
        .map(|number| number.parse().ok())
        .collect::<Option<_>>()?;
    let objects = content.get(first..)?;
    let (mut index, mut rest) = (String::new(), Vec::new());
    let mut entries = numbers.as_chunks::<2>().0.iter().peekable();
    while let Some(entry) = entries.next() {
        let end = entries.peek().map_or(objects.len(), |next| next[1]);
        // Out of order, so where each object ends is not known.
        let object = objects.get(entry[1]..end)?;
        // Its keys come before its long list.
        if !holds(&object[..object.len().min(200)], b"/Nums") {
            index.push_str(&format!("{} {} ", entry[0], rest.len()));
            rest.extend_from_slice(object);
            rest.push(b' ');
        }
    }
    Some((index.into_bytes(), rest))
}

fn holds(bytes: &[u8], word: &[u8]) -> bool {
    bytes.windows(word.len()).any(|window| window == word)
}

/// The parsed PDF, or `None` when it cannot be read.
fn load(bytes: &[u8]) -> Option<Document> {
    catch_unwind(|| {
        let options = LoadOptions::with_filter(keep);
        let mut document = Document::load_mem_with_options(bytes, options).ok()?;
        if document.is_encrypted() {
            // Many PDFs are encrypted with no password, only to restrict editing.
            document.decrypt("").ok()?;
        }
        // `lopdf` does not filter encrypted files while loading them.
        document.objects.retain(|_, object| trim(object));
        // Object streams have been unpacked, so their bytes are not needed again.
        for object in document.objects.values_mut() {
            if let Object::Stream(stream) = object
                && stream.dict.has_type(b"ObjStm")
            {
                stream.set_content(Vec::new());
            }
        }
        pdf_fonts::repair(&mut document);
        Some(document)
    })
    .ok()
    .flatten()
}

/// The text of each page; an unreadable page is empty. The PDF is untrusted, and the parser
/// panics on some damaged files.
fn page_texts(bytes: Vec<u8>, figures: Vec<Vec<Area>>) -> Result<(Vec<String>, Vec<Vec<Placed>>)> {
    let document = load(&bytes).ok_or_else(unreadable)?;
    // Freed now: the parsed document holds its own copy of everything.
    drop(bytes);
    let pages =
        catch_unwind(AssertUnwindSafe(|| document.get_pages().len())).map_err(|_| unreadable())?;
    if pages > MAX_PAGES {
        return Err(Error::LimitExceeded(format!(
            "the PDF has more than {MAX_PAGES} pages"
        )));
    }
    // The whole document in one walk. `output_doc_page` walks the page tree on every call,
    // so it is used only past a page that stops the walk.
    let mut output = PageText::new(MAX_TEXT_BYTES);
    output.figures = figures;
    let _ = catch_unwind(AssertUnwindSafe(|| {
        output_doc(&document, &mut output).map_err(|error| error.to_string())
    }));
    for number in output.pages.len() as u32 + 1..=pages as u32 {
        if output.over_limit {
            break;
        }
        let done = output.pages.len();
        let _ = catch_unwind(AssertUnwindSafe(|| {
            output_doc_page(&document, &mut output, number).map_err(|error| error.to_string())
        }));
        if output.pages.len() == done {
            output.pages.push(String::new());
            output.placed.push(Vec::new());
        }
    }
    if output.over_limit {
        return Err(Error::LimitExceeded("the PDF holds too much text".into()));
    }
    join_broken_words(&mut output.pages);
    Ok((output.pages, output.placed))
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

/// A figure on a page: where its picture is kept, if it could be drawn, and its text.
struct Shown {
    path: Option<String>,
    alt: String,
}

fn pages_of(name: &str, texts: &[String], shown: &[Vec<Shown>]) -> Vec<Page> {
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
            if let Some(figure) = paragraph
                .strip_prefix(FIGURE)
                .and_then(|rest| rest.strip_suffix(FIGURE_END))
                .and_then(|number| number.parse::<usize>().ok())
                .and_then(|number| shown.get(at)?.get(number - 1))
            {
                let alt = escape(&figure.alt);
                match &figure.path {
                    Some(path) => {
                        body.push_str(&format!("<p><img src=\"{path}\" alt=\"{alt}\"></p>"))
                    }
                    None if alt.is_empty() => {}
                    None => body.push_str(&format!("<p>{alt}</p>")),
                }
                continue;
            }
            let mut paragraph = escape(paragraph);
            for (mark, tag) in MARKS {
                paragraph = paragraph.replace(mark, tag);
            }
            // A paragraph cannot hold a table.
            match paragraph.starts_with("<table>") {
                true => body.push_str(&paragraph),
                false => body.push_str(&format!("<p>{paragraph}</p>")),
            }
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
    // Drawn from the file again after the text is read: the renderer keeps its own copy.
    let figures = Figures::open(bytes.clone());
    let areas = figures.as_ref().map(Figures::find).unwrap_or_default();
    let (texts, placed) = page_texts(bytes, areas)?;
    let mut shown: Vec<Vec<Shown>> = Vec::new();
    let mut images = Vec::new();
    for (at, list) in placed.iter().enumerate() {
        let areas: Vec<Area> = list.iter().map(|p| p.area).collect();
        let pictures = match (&figures, areas.is_empty()) {
            (Some(figures), false) => figures.draw(at, &areas),
            _ => vec![None; areas.len()],
        };
        let mut page = Vec::new();
        for (number, (figure, png)) in list.iter().zip(pictures).enumerate() {
            let path = png.map(|png| {
                let path = format!("img/page-{:06}-{}.png", at + 1, number + 1);
                images.push(Image {
                    path: path.clone(),
                    png,
                });
                path
            });
            page.push(Shown {
                path,
                alt: figure.alt.clone(),
            });
        }
        shown.push(page);
    }
    drop(figures);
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
        &pages_of(&name, &texts, &shown),
        &images,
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
        let streams: Vec<String> = pages
            .iter()
            .map(|text| format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET"))
            .collect();
        pdf_of(&streams)
    }

    /// The same, from each page's content stream.
    fn pdf_of(pages: &[String]) -> Vec<u8> {
        pdf_with(pages, &[])
    }

    /// The same, with more objects after the pages.
    fn pdf_with(pages: &[String], extra: &[&str]) -> Vec<u8> {
        pdf_in(
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",
            pages,
            extra,
        )
    }

    /// The same, with the pages' font.
    fn pdf_in(font: &str, pages: &[String], extra: &[&str]) -> Vec<u8> {
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            String::new(),
            font.to_string(),
        ];
        let mut kids = String::new();
        for stream in pages {
            let page = objects.len() + 1;
            kids.push_str(&format!("{page} 0 R "));
            objects.push(format!(
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]\
                 /Resources<</Font<</F1 3 0 R>>>>/Contents {} 0 R>>",
                page + 1
            ));
            objects.push(format!(
                "<</Length {}>>\nstream\n{stream}\nendstream",
                stream.len()
            ));
        }
        objects[1] = format!("<</Type/Pages/Kids[{kids}]/Count {}>>", pages.len());
        objects.extend(extra.iter().map(|object| object.to_string()));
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
    fn signs_a_math_font_mislabels_are_read_as_what_they_show() {
        let text = |name: &str| {
            let font = format!(
                "<</Type/Font/Subtype/Type1/BaseFont/ABCDEF+{name}\
                 /Encoding<</Type/Encoding/Differences[1/C0 188/onequarter 222/Thorn 240/eth 254/thorn]>>>>"
            );
            let stream =
                "BT /F1 12 Tf 72 720 Td (a \\274 \\360b \\376 c\\336 \\001 d) Tj ET".to_string();
            let (_dir, path) = write(&pdf_in(&font, &[stream], &[]));
            let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
            work.read_article("page-000001").unwrap().body_text
        };
        // This is TeX's symbol font, so its letters are symbols too.
        let signs = text("AdvP4C4E74");
        assert!(
            signs.contains("= (\u{230a} + \u{230b}) \u{2212}"),
            "{signs}"
        );
        // Some copies of the font name no glyphs, only the standard positions.
        let font =
            "<</Type/Font/Subtype/Type1/BaseFont/ABCDEF+AdvP4C4E74/Encoding/WinAnsiEncoding>>";
        let stream = "BT /F1 12 Tf 72 720 Td (a \\274 \\360b \\376 c\\336) Tj ET".to_string();
        let (_dir, path) = write(&pdf_in(font, &[stream], &[]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let body = work.read_article("page-000001").unwrap().body_text;
        assert!(body.contains("= (\u{230a} + \u{230b})"), "{body}");
        let font = "<</Type/Font/Subtype/Type1/BaseFont/ABCDEF+AdvP4C4E74\
                    /Encoding<</Type/Encoding/Differences[1/C138 189/onehalf]>>>>";
        let stream = "BT /F1 12 Tf 72 720 Td (E\\275v\\001) Tj ET".to_string();
        let (_dir, path) = write(&pdf_in(font, &[stream], &[]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let body = work.read_article("page-000001").unwrap().body_text;
        assert!(
            body.contains("\u{2130}[\u{22a2}]") || body.contains("\u{2130}["),
            "{body}"
        );
        // An ordinary font means what it says.
        assert!(text("Times").contains("a \u{bc} \u{f0}b \u{fe} c\u{de}"));
    }

    #[test]
    fn large_brackets_and_operators_are_read_by_their_place_in_the_font() {
        // TeX's extension font: a glyph is named for the character at its position.
        let font = "<</Type/Font/Subtype/Type1/BaseFont/ABCDEF+AdvP4C4E46\
                    /Encoding<</Type/Encoding/BaseEncoding/WinAnsiEncoding\
                    /Differences[1/C0/C1/C12 80/P 82/R 89/Y/Z 112/p 50/two]>>>>";
        let stream = "BT /F1 12 Tf 72 720 Td \
                      (\\001x\\002 \\003 PRYZp2B) Tj ET";
        let (_dir, path) = write(&pdf_in(font, &[stream.to_string()], &[]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let body = work.read_article("page-000001").unwrap().body_text;
        // Position 66 (`B`) is named nowhere, so it is taken to be where its code says.
        assert!(
            body.contains("(x) | \u{2211}\u{222b}\u{220f}\u{222b}\u{221a}\u{23a1}\u{239c}"),
            "{body}"
        );
    }

    /// A page set in TeX's extension font, whose bytes from 1 on are the glyphs `names`.
    fn extension_page(names: &str, stream: &str) -> String {
        let font = format!(
            "<</Type/Font/Subtype/Type1/BaseFont/ABCDEF+AdvP4C4E46\
             /Encoding<</Type/Encoding/BaseEncoding/WinAnsiEncoding/Differences[1{names}]>>>>"
        );
        let (_dir, path) = write(&pdf_in(&font, &[stream.to_string()], &[]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        work.read_document("page-000001").unwrap().html
    }

    /// One piece of a tall bracket. Each hangs from its origin, so rows lie below the top one.
    fn piece(x: i32, y: i32, byte: u8) -> String {
        format!("BT /F1 10 Tf {x} {y} Td (\\{byte:03o}) Tj ET ")
    }

    /// `23` and `45` name square bracket pieces.
    fn bracketed(entries: &str) -> String {
        extension_page(
            "/two/four/three/five",
            &[
                piece(90, 720, 1),
                piece(90, 705, 2),
                entries.to_string(),
                piece(160, 720, 3),
                piece(160, 705, 4),
            ]
            .concat(),
        )
    }

    #[test]
    fn a_brace_with_no_partner_keeps_its_cases_on_their_lines() {
        // Text a little smaller than the brace, as books set it.
        let stream = [
            piece(90, 720, 1),
            piece(90, 705, 2),
            "BT /F1 8 Tf 100 712 Td (x) Tj ET BT /F1 8 Tf 100 700 Td (y) Tj ET ".to_string(),
        ]
        .concat();
        let html = extension_page("/eight/colon", &stream);
        assert!(html.contains("\u{23a7} x<br"), "{html}");
        assert!(html.contains("\u{23a9} y"), "{html}");
    }

    #[test]
    fn brackets_inside_brackets_pair_from_the_inside() {
        let stream = [
            piece(90, 720, 1),
            piece(90, 705, 2),
            piece(100, 720, 1),
            piece(100, 705, 2),
            "BT /F1 10 Tf 110 706 Td (x) Tj ET ".to_string(),
            piece(116, 720, 3),
            piece(116, 705, 4),
            piece(126, 720, 3),
            piece(126, 705, 4),
        ]
        .concat();
        let html = extension_page("/two/four/three/five", &stream);
        assert!(html.contains("[[x]]"), "{html}");
    }

    #[test]
    fn a_tall_glyph_stays_in_the_row_it_hangs_into() {
        let stream = [
            piece(90, 720, 1),
            piece(90, 705, 2),
            "BT /F1 10 Tf 100 712 Td (x) Tj ET BT /F1 10 Tf 100 700 Td (z) Tj ET ".to_string(),
            // A tall parenthesis of the lower row, drawn from its top.
            piece(106, 708, 5),
            piece(160, 720, 3),
            piece(160, 705, 4),
        ]
        .concat();
        let html = extension_page("/two/four/three/five/C16", &stream);
        assert!(html.contains("\u{23a1} x \u{23a4}<br"), "{html}");
        assert!(html.contains("\u{23a3} z"), "{html}");
        assert!(html.contains("( \u{23a6}"), "{html}");
    }

    #[test]
    fn a_matrix_keeps_its_rows_and_columns() {
        let entries = [
            (100, 712, "x"),
            (130, 712, "y"),
            (100, 700, "z"),
            (130, 700, "w"),
        ]
        .map(|(x, y, c)| format!("BT /F1 10 Tf {x} {y} Td ({c}) Tj ET "))
        .concat();
        let html = bracketed(&entries);
        assert!(html.contains("\u{23a1} x\u{2003}y \u{23a4}<br"), "{html}");
        assert!(html.contains("\u{23a3} z\u{2003}w \u{23a6}"), "{html}");
    }

    #[test]
    fn tall_brackets_around_one_line_are_ordinary_brackets() {
        let html = bracketed("BT /F1 10 Tf 100 706 Td (x) Tj ET ");
        assert!(html.contains("[x]"), "{html}");
    }

    /// The text of one page set in the named font, with no tables of its own, as the
    /// Elsevier symbol fonts are.
    fn read_as(name: &str, text: &str) -> String {
        let font = format!("<</Type/Font/Subtype/Type1/BaseFont/ABCDEF+{name}>>");
        let stream = format!("BT /F1 10 Tf 72 720 Td ({text}) Tj ET");
        let (_dir, path) = write(&pdf_in(&font, &[stream], &[]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let body = work.read_article("page-000001").unwrap().body_text;
        body.split_once('\n')
            .map_or(body.clone(), |(_, text)| text.to_string())
    }

    #[test]
    fn symbol_and_greek_fonts_read_as_what_they_draw() {
        for (font, text, shown) in [
            ("AdvPS4721B4", "qljabgG", "θλψαβγΓ"),
            ("AdvPS4721B4", "uvwx", "ω∂ϑξ"),
            ("AdvPS3F4C13", "DSmf4", "ΔΣμϕφ"),
            ("AdvPS4731B1", "N f", "∞ ∝"),
            ("AdvPS40C6FB", "/ 0 r", "→ ⇒ |"),
            ("AdvP4C4E51", "0:5; a=q", "0.5, a/q"),
            ("AdvP4C4E74", "f x g h x i", "{ § } ⟨ § ⟩"),
            ("AdvPA1B9", "Aif", "Азе"),
            ("AdvPSA49F", "RS", "ℝ𝕊"),
            ("AdvPSMP10", "s", "τ"),
            ("AdvPS44A44B", "1e2 d", "1–2 —"),
            ("AdvPS3FDD77", "h s z", "≡ ≠ ≈"),
            ("AdvMathPi1", "a $ z", "α ≥ ζ"),
            ("AdvMathPi4", "b V", "β Ω"),
            ("AdvPS586B", "a 5 1 6 3 2 0", "a = + ± × − ″"),
            ("AdvP4C4E74", "2 62", "∈ ∉"),
            ("AdvP4C4E51", "@` q", "∂ℓ q"),
            ("AdvPSMP13", "e +", "ε ∑"),
            ("AdvPSMP11", "e s", "ε τ"),
            ("AdvPS3D56D5", "u", "θ"),
            ("MathematicalPi-One", "q", "q"),
            ("AdvPi2", "a y D", "α θ Δ"),
            ("SymbolItalic", "d m - q", "δ μ − θ"),
            ("AdvP4C4E51", "! \\013 \\025", "ω α λ"),
            ("AdvPi112", "w s", "χ σ"),
            ("AdvTpi4", "5", "="),
            // A code the table says nothing for still reads as itself.
            ("AdvPS4721B4", "q = 1", "θ = 1"),
        ] {
            assert_eq!(read_as(font, text).trim(), shown, "{font} {text}");
        }
    }

    #[test]
    fn a_symbol_font_with_a_wrong_character_table_reads_by_its_glyph_names() {
        let font = "<</Type/Font/Subtype/Type1/BaseFont/ABCDEF+Symbol\
                    /Encoding<</Type/Encoding/BaseEncoding/WinAnsiEncoding\
                    /Differences[27/theta/pi]>>/ToUnicode 6 0 R>>";
        let map = "1 begincodespacerange <00> <FF> endcodespacerange\n\
                   2 beginbfchar <1B> <0071> <1C> <0070> endbfchar";
        let map = format!("<</Length {}>>\nstream\n{map}\nendstream", map.len());
        let stream = "BT /F1 10 Tf 72 720 Td (\\033 and \\034) Tj ET".to_string();
        let (_dir, path) = write(&pdf_in(font, &[stream], &[&map]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let body = work.read_article("page-000001").unwrap().body_text;
        assert!(body.contains("θ and π"), "{body}");
    }

    #[test]
    fn a_truetype_copy_of_a_tex_font_reads_by_its_positions() {
        // WinAnsi codes: ® is TeX position 11, ¡ is 0, ! and : are where TeX keeps them.
        for (font, text, shown) in [
            ("CMMI10", "\\256\\257 a : !", "αβ a . ω"),
            ("CMSY10", "\\241 ! 2 f g", "− → ∈ { }"),
            ("CMR10", "\\241 = 1", "Γ = 1"),
        ] {
            let font = format!(
                "<</Type/Font/Subtype/TrueType/BaseFont/ABCDEF+{font}\
                 /Encoding/WinAnsiEncoding>>"
            );
            let stream = format!("BT /F1 10 Tf 72 720 Td ({text}) Tj ET");
            let (_dir, path) = write(&pdf_in(&font, &[stream], &[]));
            let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
            let body = work.read_article("page-000001").unwrap().body_text;
            assert!(body.contains(shown), "{body}");
        }
    }

    #[test]
    fn a_running_head_and_foot_drawn_mid_text_are_read_at_the_edges() {
        let font = "<</Type/Font/Subtype/Type1/BaseFont/Times-Roman>>";
        let stream = "BT /F1 10 Tf 72 600 Td (The sentence starts) Tj ET \
                      BT /F1 9 Tf 72 40 Td (Foot 12) Tj ET BT /F1 9 Tf 72 760 Td (Head 12) Tj ET \
                      BT /F1 10 Tf 72 588 Td (and goes on) Tj 0 -12 Td (to its end.) Tj ET";
        let (_dir, path) = write(&pdf_in(font, &[stream.to_string()], &[]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let body = work.read_article("page-000001").unwrap().body_text;
        let at = |text: &str| body.find(text).unwrap();
        assert!(at("Head 12") < at("The sentence"), "{body}");
        assert!(at("and goes on") < at("Foot 12"), "{body}");
        assert!(at("to its end.") < at("Foot 12"), "{body}");
    }

    #[test]
    fn a_large_initial_joins_its_word_and_a_jump_back_parts_two() {
        let font = "<</Type/Font/Subtype/Type1/BaseFont/Times-Roman>>";
        // A small-capitals word, then a label and the next column's text a touch lower.
        let stream = "BT /F1 9.5 Tf 72 700 Td (I) Tj /F1 7.5 Tf 3.99 0 Td (NJURY) Tj ET \
                      BT /F1 10 Tf 300 650 Td (TABLE 1) Tj ET BT /F1 10 Tf 72 649 Td (of the) Tj ET";
        let (_dir, path) = write(&pdf_in(font, &[stream.to_string()], &[]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let body = work.read_article("page-000001").unwrap().body_text;
        assert!(body.contains("INJURY"), "{body}");
        assert!(body.contains("TABLE 1 of the"), "{body}");
    }

    #[test]
    fn letterspaced_words_stay_whole_and_the_typesetters_stamp_is_left_out() {
        // A typesetter's stamp sits above the page; the heading is tracked out and kerned.
        // The second line spaces all its letters wide and pulls back all but the word gaps;
        // the third is a heading spaced just as wide that pulls nothing back.
        // Last, a space marked as a hyphenation point that was not used.
        let font = "<</Type/Font/Subtype/Type1/BaseFont/Times-Roman>>";
        let stream = "BT /F1 1 Tf 10 0 0 10 72 700 Tm 0.15 Tc [(Bibliog)-12(raph)14(y)] TJ \
                      0 -2 TD 0.38 Tc [(a)380(si)380(n)(t)380(h)380(e)] TJ \
                      0 -2 TD 0.3 Tc [(edit)-12(ion)] TJ \
                      0 Tc 10 0 0 10 72 500 Tm (infor) Tj /Span <</ActualText<FEFF00AD>>> BDC ( ) Tj EMC \
                      1.944 0 Td (mation) Tj \
                      10 0 0 10 98 1041 Tm (b_C 1/2/05 10:19 AM Page 4) Tj ET";
        let (_dir, path) = write(&pdf_in(font, &[stream.to_string()], &[]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let body = work.read_article("page-000001").unwrap().body_text;
        assert!(body.contains("Bibliography"), "{body}");
        assert!(body.contains("as in the"), "{body}");
        assert!(body.contains("edition"), "{body}");
        assert!(body.contains("information"), "{body}");
        assert!(!body.contains("10:19"), "{body}");
    }

    #[test]
    fn hats_and_dots_join_the_letter_after_them() {
        // Position 94 is the hat of the accent font, 95 its dot, `b` the Greek beta.
        let fonts = "<</Type/Font/Subtype/Type1/BaseFont/ABCDEF+AdvP4C4E59>>";
        let stream = "BT /F1 10 Tf 72 720 Td (^x and _y) Tj ET".to_string();
        let (_dir, path) = write(&pdf_in(fonts, &[stream], &[]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let body = work.read_article("page-000001").unwrap().body_text;
        assert!(body.contains("x\u{302} and \u{1e8f}"), "{body}");
    }

    #[test]
    fn an_accent_drawn_before_its_letter_joins_it() {
        let font = "<</Type/Font/Subtype/Type1/BaseFont/ABCDEF+AdvP4C4E59\
                    /Encoding<</Type/Encoding/BaseEncoding/WinAnsiEncoding\
                    /Differences[1/C19/C20/C21/C22]>>>>";
        let stream = "BT /F1 12 Tf 72 720 Td (Babi\\001c Sta\\002sa Chos\\003on M\\004anoa) Tj ET";
        let (_dir, path) = write(&pdf_in(font, &[stream.to_string()], &[]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let body = work.read_article("page-000001").unwrap().body_text;
        let expected = "Babi\u{107} Sta\u{161}a Chos\u{14f}n M\u{101}noa";
        assert!(body.contains(expected), "{body}");
    }

    #[test]
    fn what_text_extraction_never_reads_is_not_kept() {
        // Objects 6 to 9; a tagged PDF's structure tree can fill gigabytes.
        let bytes = pdf_with(
            &[String::new()],
            &[
                "<</Nums[0 [1 0 R 2 0 R]]>>",
                "<</S/P/P 1 0 R/K 0>>",
                "<</Type/Annot/Subtype/Link/Rect[0 0 1 1]>>",
                "<</Type/XObject/Subtype/Image/Width 1/Height 1/Length 4>>\nstream\nabcd\nendstream",
            ],
        );
        let document = load(&bytes).unwrap();
        for number in 6..=8 {
            assert!(!document.objects.contains_key(&(number, 0)), "{number}");
        }
        let image = document.objects[&(9, 0)].as_stream().unwrap();
        assert!(image.content.is_empty());
    }

    #[test]
    fn an_encrypted_pdf_is_trimmed_the_same_way() {
        use pdf_extract::{EncryptionState, EncryptionVersion, Object, Permissions};
        let bytes = pdf_with(&[String::new()], &["<</S/P/P 1 0 R/K 0>>"]);
        let mut plain = Document::load_mem(&bytes).unwrap();
        let id = Object::string_literal("id");
        plain.trailer.set("ID", vec![id.clone(), id]);
        let state = EncryptionState::try_from(EncryptionVersion::V2 {
            document: &plain,
            owner_password: "owner",
            user_password: "",
            key_length: 128,
            permissions: Permissions::all(),
        })
        .unwrap();
        plain.encrypt(&state).unwrap();
        let mut locked = Vec::new();
        plain.save_to(&mut locked).unwrap();
        let document = load(&locked).unwrap();
        assert_eq!(document.get_pages().len(), 1);
        assert!(!document.objects.contains_key(&(6, 0)));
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

    /// Eight slanted strokes round a label: a drawing, with the text between a line before
    /// it and a line after.
    fn drawing() -> String {
        let strokes: String = (0..8)
            .map(|i| format!("{} 400 m {} 520 l S\n", 100 + i * 20, 130 + i * 20))
            .collect();
        format!(
            "{strokes}{}",
            placed(&[
                (72, 700, "The line before the figure."),
                (110, 450, "Alpha label"),
                (72, 300, "The line after the figure."),
            ])
        )
    }

    #[test]
    fn a_drawing_becomes_a_picture_in_its_place_with_its_labels_as_the_alternative_text() {
        let (_dir, path) = write(&pdf_of(&[drawing()]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let document = work.read_document("page-000001").unwrap().html;
        let at = |part: &str| {
            document
                .find(part)
                .unwrap_or_else(|| panic!("{part}: {document}"))
        };
        assert!(at("The line before") < at("<img"), "{document}");
        assert!(at("<img") < at("The line after"), "{document}");
        assert!(
            document.contains("src=\"img/page-000001-1.png\""),
            "{document}"
        );
        assert!(document.contains("alt=\"Alpha label\""), "{document}");
        assert!(!document.contains("<p>Alpha label"), "{document}");
        let png = work.read_asset("img/page-000001-1.png").unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn bars_of_different_lengths_on_one_line_are_a_picture_and_cells_are_not() {
        let bars: String = [50, 80, 30, 65, 90]
            .iter()
            .enumerate()
            .map(|(i, h)| format!("{} 400 20 {h} re f\n", 100 + i * 30))
            .collect();
        let (_dir, path) = write(&pdf_of(&[format!(
            "{bars}{}",
            placed(&[(72, 700, "Bars.")])
        )]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let document = work.read_document("page-000001").unwrap().html;
        assert!(document.contains("<img"), "{document}");
        // The same boxes, as equal cells in rows, stay text.
        let cells: String = (0..5)
            .map(|i| format!("{} 400 20 50 re f\n", 100 + i * 30))
            .collect();
        let (_dir, path) = write(&pdf_of(&[format!(
            "{cells}{}",
            placed(&[(72, 700, "Cells.")])
        )]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let document = work.read_document("page-000001").unwrap().html;
        assert!(!document.contains("<img"), "{document}");
    }

    #[test]
    fn boxes_of_one_size_are_a_picture_only_under_a_figure_caption() {
        let cells: String = (0..5)
            .map(|i| format!("{} 400 20 50 re f\n", 100 + i * 30))
            .collect();
        for (caption, picture) in [
            ("Figure 1 Five boxes.", true),
            ("Table 1 Five boxes.", false),
        ] {
            let (_dir, path) = write(&pdf_of(&[format!(
                "{cells}{}",
                placed(&[(72, 700, "Text."), (100, 380, caption)])
            )]));
            let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
            let document = work.read_document("page-000001").unwrap().html;
            assert_eq!(document.contains("<img"), picture, "{document}");
            assert!(document.contains(caption), "{document}");
        }
    }

    #[test]
    fn a_page_of_only_a_drawing_is_not_refused() {
        let strokes: String = (0..8)
            .map(|i| format!("{} 400 m {} 520 l S\n", 100 + i * 20, 130 + i * 20))
            .collect();
        let (_dir, path) = write(&pdf_of(&[strokes]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let document = work.read_document("page-000001").unwrap().html;
        assert!(document.contains("<img"), "{document}");
    }

    #[test]
    fn a_drawing_on_a_turned_page_keeps_its_labels_and_its_place() {
        let (_dir, path) = write(&pdf_of(&[format!("q 0 1 -1 0 792 0 cm\n{}Q", drawing())]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let document = work.read_document("page-000001").unwrap().html;
        let at = |part: &str| {
            document
                .find(part)
                .unwrap_or_else(|| panic!("{part}: {document}"))
        };
        assert!(document.contains("alt=\"Alpha label\""), "{document}");
        assert!(at("The line before") < at("<img"), "{document}");
        assert!(at("<img") < at("The line after"), "{document}");
    }

    #[test]
    fn raised_and_lowered_text_stays_raised_and_lowered() {
        // x, a raised 2, " + a", a lowered i, " = y".
        let stream = "BT /F1 12 Tf 72 720 Td (x) Tj /F1 8 Tf 6 4 Td (2) Tj \
                      /F1 12 Tf 4.5 -4 Td ( + a) Tj /F1 8 Tf 20.4 -2 Td (i) Tj \
                      /F1 12 Tf 4 2 Td (= y) Tj ET";
        let (_dir, path) = write(&pdf_of(&[stream.to_string()]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let html = work.read_document("page-000001").unwrap().html;
        assert!(html.contains("x<sup>2</sup> + a<sub>i</sub> = y"), "{html}");
    }

    /// The first page's HTML after converting a PDF with this content stream.
    fn first_page(stream: &str) -> String {
        let (_dir, path) = write(&pdf_of(&[stream.to_string()]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        work.read_document("page-000001").unwrap().html
    }

    fn line(x: f64, y: f64, text: &str) -> String {
        format!("BT /F1 10 Tf {x} {y} Td ({text}) Tj ET ")
    }

    #[test]
    fn a_fraction_bar_becomes_a_slash() {
        // Drawn as a stroked line and as a thin filled box, as different writers do.
        for bar in ["0.4 w 91 702.5 m 109 702.5 l S ", "91 702.3 18 0.4 re f "] {
            let stream = [
                line(72.0, 700.0, "x ="),
                line(91.5, 704.5, "a+b"),
                bar.to_string(),
                line(97.0, 694.0, "2"),
                line(113.0, 700.0, "end"),
            ]
            .concat();
            let html = first_page(&stream);
            assert!(html.contains("x = (a+b)/2 end"), "{html}");
        }
    }

    #[test]
    fn a_heading_ruled_over_two_columns_is_not_a_fraction() {
        let stream = [
            line(95.8, 704.5, "BLEU"),
            "0.4 w 72 702.5 m 145.7 702.5 l S ".to_string(),
            line(72.0, 694.0, "EN-DE"),
            line(115.1, 694.0, "EN-FR"),
        ]
        .concat();
        let html = first_page(&stream);
        assert!(!html.contains(")/("), "{html}");
    }

    #[test]
    fn rows_of_a_ruled_table_are_not_fractions() {
        // Numbers centred between lines of one width, as in a table.
        let mut stream = String::new();
        for row in 0..4 {
            let y = 700.0 - f64::from(row) * 14.0;
            stream.push_str(&line(94.0, y, "12"));
            stream.push_str(&format!("0.4 w 91 {0} m 109 {0} l S ", y - 4.0));
        }
        let html = first_page(&stream);
        assert!(!html.contains("12/12"), "{html}");
    }

    #[test]
    fn a_line_between_two_passages_is_not_a_fraction_bar() {
        let stream = [
            line(
                72.0,
                704.5,
                "one two three four five six seven eight nine ten eleven",
            ),
            "0.4 w 72 702.5 m 320 702.5 l S ".to_string(),
            line(
                72.0,
                694.0,
                "one two three four five six seven eight nine ten eleven",
            ),
        ]
        .concat();
        let html = first_page(&stream);
        assert!(!html.contains(")/("), "{html}");
    }

    #[test]
    fn a_line_drawn_apart_from_its_text_is_not_a_fraction_bar() {
        // Table borders and diagram links are drawn on their own, not between the two
        // things that happen to be above and below them.
        let bar = "0.4 w 91 702.5 m 109 702.5 l S ".to_string();
        let above = line(91.5, 704.5, "a+b");
        let below = line(97.0, 694.0, "2");
        let other = line(72.0, 500.0, "words drawn somewhere else on the page");
        for stream in [
            [above.as_str(), &below, &other, &bar].concat(),
            [above.as_str(), &bar, &other, &below].concat(),
        ] {
            let html = first_page(&stream);
            assert!(!html.contains("(a+b)/2"), "{html}");
        }
    }

    #[test]
    fn a_fraction_inside_a_fraction_is_read() {
        let stream = [
            line(97.0, 716.0, "1"),
            "0.4 w 95 713 m 105 713 l S ".to_string(),
            line(97.0, 704.5, "a"),
            "0.4 w 91 702.5 m 109 702.5 l S ".to_string(),
            line(97.0, 694.0, "2"),
        ]
        .concat();
        let html = first_page(&stream);
        assert!(html.contains("(1/a)/2"), "{html}");
    }

    #[test]
    fn an_underline_is_not_a_fraction_bar() {
        // "Alpha" underlined in a sentence, with the next line close under it.
        let stream = [
            line(72.0, 700.0, "see Alpha now"),
            "0.4 w 89 698.5 m 117 698.5 l S ".to_string(),
            line(72.0, 688.0, "and then more text"),
        ]
        .concat();
        let html = first_page(&stream);
        assert!(html.contains("see Alpha now"), "{html}");
        assert!(!html.contains(")/("), "{html}");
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

    /// Each piece of text at its own place, in 10 point type.
    fn placed(pieces: &[(i32, i32, &str)]) -> String {
        pieces
            .iter()
            .map(|(x, y, text)| format!("BT /F1 10 Tf {x} {y} Td ({text}) Tj ET\n"))
            .collect()
    }

    /// The article of a one-page PDF, as HTML and as text.
    fn page_of(stream: String) -> (String, String) {
        let (_dir, path) = write(&pdf_of(&[stream]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let html = work.read_document("page-000001").unwrap().html;
        (html, work.read_article("page-000001").unwrap().body_text)
    }

    const TABLE: [(i32, i32, &str); 9] = [
        (72, 690, "Item"),
        (200, 690, "Status"),
        (300, 690, "Count"),
        (72, 670, "Alpha"),
        (200, 670, "open"),
        (300, 670, "12"),
        (72, 658, "Beta"),
        (200, 658, "closed"),
        (300, 658, "7"),
    ];

    #[test]
    fn a_table_between_lines_keeps_its_rows_and_columns() {
        // The same three lines, stroked, and as thin outlines filled with an operator that
        // `pdf-extract` does not know.
        let stroked = "72 702 m 360 702 l S 72 684 m 360 684 l S 72 650 m 360 650 l S\n";
        let filled: String = [702, 684, 650]
            .iter()
            .map(|y| format!("q 1 0 0 1 72 {y} cm 0 0 m 288 0 l 288 -.5 l 0 -.5 l b* Q\n"))
            .collect();
        for lines in [stroked, &filled] {
            let (html, text) = page_of(format!(
                "{lines}{}{}",
                placed(&[(72, 730, "Before it.")]),
                placed(&TABLE)
            ));
            let bare: String = html.split_whitespace().collect();
            assert!(
                bare.contains("<td>Alpha</td><td>open</td><td>12<tr><td>Beta</td>"),
                "{html}"
            );
            assert!(bare.contains("<td>Item</td><td>Status</td>"), "{html}");
            assert!(!text.contains("Alphaopen"), "{text}");
        }
    }

    #[test]
    fn columns_of_prose_between_page_lines_are_not_a_table() {
        let line = "Alpha beta gamma delta epsilon zeta eta theta";
        let mut pieces = Vec::new();
        for x in [72, 320] {
            pieces.extend((0..20).map(|row| (x, 690 - row * 12, line)));
        }
        let lines = "72 702 m 540 702 l S 72 440 m 540 440 l S\n";
        let (html, _) = page_of(format!("{lines}{}", placed(&pieces)));
        assert!(!html.contains("<table"), "{html}");
    }

    #[test]
    fn sideways_and_slanted_text_is_read_along_its_own_line() {
        let upright = placed(&[(
            100,
            700,
            "Upright text on the page, more of it than the rest.",
        )]);
        let sideways = "BT /F1 10 Tf 0 1 -1 0 60 300 Tm (12.5) Tj ET\n\
                        BT /F1 10 Tf 0 1 -1 0 60 360 Tm (70.1) Tj ET\n\
                        BT /F1 10 Tf 0 1 -1 0 72 300 Tm (Next line) Tj ET\n\
                        BT /F1 10 Tf .7071 .7071 -.7071 .7071 300 300 Tm (Slanted label) Tj ET\n";
        let (_, text) = page_of(format!("{sideways}{upright}"));
        for part in ["12.5 70.1", "Next line", "Slanted label", "Upright text on"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(text.find("Upright") < text.find("12.5"), "{text}");
    }

    #[test]
    fn the_letter_on_the_edge_of_a_page_is_left_out() {
        let body: Vec<(i32, i32, &str)> = (0..5)
            .map(|row| (90, 700 - row * 12, "A line of the page."))
            .collect();
        let (_, text) = page_of(placed(&body) + &placed(&[(590, 500, "Q")]));
        assert!(!text.contains('Q'), "{text}");
        // One that begins a line stays.
        let (_, text) = page_of(placed(&body) + &placed(&[(90, 500, "Q")]));
        assert!(text.contains('Q'), "{text}");
    }

    #[test]
    fn number_trees_are_dropped_before_they_are_parsed() {
        let first = "7 0 8 21 9 60 ";
        let objects = "<</Type/Font/A 1>>   <</Limits[0 9]/Nums[0[null null null]]>><</Type/Page>>";
        let at = objects.find("<</Limits").unwrap();
        assert_eq!(at, 21);
        let last = objects.find("<</Type/Page").unwrap();
        let first = first.replace("60", &last.to_string());
        let mut dict = Dictionary::new();
        dict.set("First", first.len() as i64);
        let (index, rest) =
            without_number_trees(format!("{first}{objects}").as_bytes(), &dict).unwrap();
        assert_eq!(index, b"7 0 9 22 ");
        assert_eq!(rest, b"<</Type/Font/A 1>>    <</Type/Page>> ");
        assert!(without_number_trees(b"7 0 <</A 1>>", &dict).is_none());
    }

    #[test]
    fn two_words_the_book_also_writes_apart_are_not_joined() {
        let mut pages = vec!["we set up a setup here\n".repeat(30) + "a zeta\nup end"];
        pages[0].push_str("\nsay zetaup now\nsay zeta up now\n");
        pages[0].push_str(&"say zetaup now\n".repeat(30));
        join_broken_words(&mut pages);
        assert!(pages[0].contains("a zeta\nup end"));
        let mut pages = vec!["say zetaup now\n".repeat(30) + "a zeta\nup end"];
        join_broken_words(&mut pages);
        assert!(pages[0].contains("a zetaup"), "{}", pages[0]);
    }

    /// The rows of the tables on a page, each as its cells joined by `|`.
    fn rows(html: &str) -> Vec<String> {
        html.split("<tr><td>")
            .skip(1)
            .map(|row| {
                let row = row.split("</td></tr>").next().unwrap_or_default();
                row.replace("</td><td>", "|").replace('\n', "/")
            })
            .collect()
    }

    fn level(x0: i32, x1: i32, y: i32) -> String {
        format!("{x0} {y} m {x1} {y} l S\n")
    }

    #[test]
    fn a_caption_lets_a_table_hold_long_cells_that_run_on() {
        let lines = level(72, 400, 702) + &level(72, 400, 610);
        let cells = [
            (72, 690, "Alpha"),
            (150, 690, "The first of the entries, told at some length"),
            (160, 678, "and then told over a further line of the cell"),
            (160, 666, "and over yet another line of the same cell"),
            (160, 654, "and to the end of it on a line of its own"),
            (72, 642, "Beta"),
            (150, 642, "The second of the entries, told at some length"),
            (72, 630, "Gamma"),
            (150, 630, "The third"),
        ];
        let caption = placed(&[(72, 710, "Table 1  Entries by group")]);
        let (html, _) = page_of(format!("{caption}{lines}{}", placed(&cells)));
        let found = rows(&html);
        assert_eq!(found.len(), 3, "{html}");
        assert!(found[0].starts_with("Alpha|The first"), "{html}");
        assert!(found[0].ends_with("on a line of its own"), "{html}");
        // Without the caption the same page could be anything.
        let (html, _) = page_of(format!("{lines}{}", placed(&cells)));
        assert!(!html.contains("<table"), "{html}");
    }

    #[test]
    fn a_ruled_table_under_a_figure_caption_is_still_read_as_a_table() {
        let lines = level(72, 400, 702) + &level(72, 400, 650) + &level(72, 400, 610);
        let caption = placed(&[(72, 590, "Figure 1  Entries by group")]);
        let (_dir, path) = write(&pdf_of(&[format!("{lines}{}{caption}", placed(&TABLE))]));
        let mut work = source::open(&convert_pdf(&path).unwrap()).unwrap();
        let html = work.read_document("page-000001").unwrap().html;
        assert!(html.contains("<table"), "{html}");
        assert!(!html.contains("<img"), "{html}");
    }

    #[test]
    fn a_sideways_table_that_runs_on_to_the_next_page_needs_no_last_line() {
        let mut stream = String::new();
        for x in [100, 120] {
            stream += &format!("{x} 100 m {x} 500 l S\n");
        }
        let mut put = |x: i32, y: i32, text: &str| {
            stream += &format!("BT /F1 10 Tf 0 1 -1 0 {x} {y} Tm ({text}) Tj ET\n");
        };
        put(92, 100, "Table 2  Continued");
        put(114, 100, "Item");
        put(114, 300, "Status");
        for row in 0..8 {
            put(134 + row * 14, 100, "Alpha");
            put(134 + row * 14, 300, "open");
        }
        let (html, _) = page_of(stream);
        let found = rows(&html);
        assert_eq!(found.len(), 9, "{html}");
        assert_eq!(found[1], "Alpha|open");
    }

    #[test]
    fn figures_set_apart_by_wide_letter_spacing_are_not_one_number() {
        let (_, text) = page_of("BT /F1 10 Tf 25 Tc 72 700 Td (101) Tj ET\n".to_owned());
        assert!(text.contains("1 0 1"), "{text}");
        // Tracking still is.
        let (_, text) = page_of("BT /F1 10 Tf 3 Tc 72 700 Td (WORD) Tj ET\n".to_owned());
        assert!(text.contains("WORD"), "{text}");
    }

    #[test]
    fn the_strokes_of_a_map_leave_room_for_the_lines_of_a_table() {
        let map = "300 300 m 300 301 l S\n".repeat(6000);
        let lines = level(72, 360, 702) + &level(72, 360, 684) + &level(72, 360, 650);
        let (html, _) = page_of(format!("{map}{lines}{}", placed(&TABLE)));
        assert_eq!(rows(&html).len(), 3, "{html}");
    }

    #[test]
    fn two_ruled_tables_in_one_frame_keep_a_row_for_each_line() {
        let mut stream: String = [702, 684, 650, 632, 598]
            .iter()
            .map(|y| level(72, 360, *y))
            .collect();
        stream += &placed(&TABLE);
        let lower: Vec<_> = TABLE.iter().map(|&(x, y, t)| (x, y - 52, t)).collect();
        stream += &placed(&lower);
        let (html, _) = page_of(stream);
        let found = rows(&html);
        assert_eq!(found.len(), 6, "{html}");
        assert_eq!(found[2], "Beta|closed|7");
    }

    #[test]
    fn a_table_does_not_run_on_past_the_caption_of_the_next() {
        let mut stream: String = [702, 684, 650, 610, 592, 558]
            .iter()
            .map(|y| level(72, 360, *y))
            .collect();
        stream += &placed(&TABLE);
        stream += &placed(&[(72, 620, "Table 2  More of them")]);
        let lower: Vec<_> = TABLE.iter().map(|&(x, y, t)| (x, y - 92, t)).collect();
        stream += &placed(&lower);
        let (html, _) = page_of(stream);
        assert_eq!(html.matches("<table>").count(), 2, "{html}");
        assert!(
            rows(&html).iter().all(|row| !row.contains("More")),
            "{html}"
        );
    }

    #[test]
    fn a_fraction_in_a_box_is_still_a_fraction() {
        let boxes = "80 670 60 40 re S\n".repeat(3);
        let (_, text) = page_of(format!(
            "{boxes}{}{}{}",
            placed(&[(98, 695, "C")]),
            level(90, 112, 690),
            placed(&[(91, 680, "k+1")])
        ));
        assert!(text.contains("C/(k+1)"), "{text}");
    }
}
