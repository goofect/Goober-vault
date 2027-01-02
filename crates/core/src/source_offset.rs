//! Revision-scoped offsets between the editor's LF-normalized UTF-16 document and the
//! exact UTF-8 bytes stored in a note.

use std::ops::Range;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineTerminator {
    Lf,
    CrLf,
    Cr,
}

/// One change in CodeMirror's LF-normalized UTF-16 document coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SourceEdit {
    pub from: u32,
    pub to: u32,
    pub insert: String,
}

/// A run of the old text that is still in the new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kept {
    pub old: usize,
    pub new: usize,
    pub len: usize,
}

/// What `apply_editor_batches` leaves of `source`.
pub(crate) fn kept_by_editor_batches(
    source: &str,
    batches: &[Vec<SourceEdit>],
) -> Result<Vec<Kept>, OffsetMapError> {
    let mut current = source.to_string();
    let mut kept = vec![Kept {
        old: 0,
        new: 0,
        len: source.len(),
    }];
    for batch in batches.iter().filter(|batch| !batch.is_empty()) {
        let offsets = SourceOffsetMap::new(current.as_bytes())?;
        let next = offsets.apply_editor_edits(batch)?;
        // Each edit as the bytes it takes out and the number it puts in.
        let mut cuts = batch
            .iter()
            .map(|edit| {
                let start = offsets.source_byte_from_editor_utf16(edit.from as usize)?;
                let end = offsets.source_byte_from_editor_utf16(edit.to as usize)?;
                let lines = edit.insert.replace("\r\n", "\n").replace('\r', "\n");
                let put = lines.replace('\n', offsets.dominant.text()).len();
                Ok((start, end, put))
            })
            .collect::<Result<Vec<_>, OffsetMapError>>()?;
        cuts.sort_unstable();
        kept = kept.iter().flat_map(|run| cut_run(*run, &cuts)).collect();
        current = next;
    }
    Ok(kept)
}

/// The parts of `run` that `cuts` leave, where they are afterwards.
fn cut_run(run: Kept, cuts: &[(usize, usize, usize)]) -> Vec<Kept> {
    let end = run.new + run.len;
    let (mut at, mut put, mut taken) = (run.new, 0, 0);
    let mut left = Vec::new();
    let mut keep = |from: usize, to: usize, put: usize, taken: usize| {
        if to > from {
            left.push(Kept {
                old: run.old + (from - run.new),
                new: from + put - taken,
                len: to - from,
            });
        }
    };
    for &(start, stop, added) in cuts {
        if stop > at {
            if start >= end {
                break;
            }
            keep(at, start, put, taken);
            at = stop;
        }
        put += added;
        taken += stop - start;
    }
    keep(at, end, put, taken);
    left
}

/// Applies a sequence of editor transactions to exact source text. Each transaction is
/// mapped from a fresh immutable offset map for the source produced by the previous one.
pub fn apply_editor_batches(
    source: &str,
    batches: &[Vec<SourceEdit>],
) -> Result<String, OffsetMapError> {
    let mut current = source.to_string();
    for batch in batches {
        if batch.is_empty() {
            continue;
        }
        let offsets = SourceOffsetMap::new(current.as_bytes())?;
        current = offsets.apply_editor_edits(batch)?;
    }
    Ok(current)
}

/// A byte order mark is not part of a settings file's text. Hashes still cover the whole file.
pub(crate) fn without_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

impl LineTerminator {
    fn text(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }

    fn byte_len(self) -> usize {
        self.text().len()
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum OffsetMapError {
    #[error("source is not valid UTF-8")]
    InvalidUtf8,
    #[error("offset is outside the source document")]
    OutOfBounds,
    #[error("offset is inside a UTF-8 character or UTF-16 surrogate pair")]
    NotCharacterBoundary,
    #[error("offset is inside a CRLF line ending")]
    InsideCrLf,
    #[error("offset is inside the UTF-8 byte-order mark")]
    InsideBom,
    #[error("edit range starts after it ends")]
    ReversedRange,
}

#[derive(Debug, Clone)]
struct LineMap {
    source_start: usize,
    source_content_end: usize,
    source_terminator_end: usize,
    editor_utf16_start: usize,
    editor_content_utf16_len: usize,
    terminator: Option<LineTerminator>,
}

/// Maps one exact source revision to the LF-normalized document an editor sees.
/// Offsets are absolute UTF-16 code-unit positions on the editor side and UTF-8 byte
/// offsets on the source side. The map rejects positions inside a character or CRLF.
#[derive(Debug, Clone)]
pub struct SourceOffsetMap {
    source: String,
    editor_text: String,
    lines: Vec<LineMap>,
    terminators: Vec<LineTerminator>,
    dominant: LineTerminator,
    bom_len: usize,
    revision_hash: String,
    editor_utf16_len: usize,
}

impl SourceOffsetMap {
    /// Builds a map from exact file bytes. Invalid UTF-8 is rejected so callers never patch
    /// through replacement characters.
    pub fn new(source: &[u8]) -> Result<Self, OffsetMapError> {
        let source = std::str::from_utf8(source)
            .map_err(|_| OffsetMapError::InvalidUtf8)?
            .to_string();
        let bom_len = if source.starts_with('\u{feff}') { 3 } else { 0 };
        let body = &source[bom_len..];
        let bytes = body.as_bytes();
        let mut editor_text = String::with_capacity(body.len());
        let mut lines = Vec::new();
        let mut terminators = Vec::new();
        let mut source_line_start = 0usize;
        let mut editor_utf16_start = 0usize;
        let mut at = 0usize;

        while at < bytes.len() {
            let terminator = match bytes[at] {
                b'\n' => Some(LineTerminator::Lf),
                b'\r' if bytes.get(at + 1) == Some(&b'\n') => Some(LineTerminator::CrLf),
                b'\r' => Some(LineTerminator::Cr),
                _ => None,
            };
            let Some(terminator) = terminator else {
                at += 1;
                continue;
            };

            let source_content_end = at;
            let source_terminator_end = at + terminator.byte_len();
            let line = &body[source_line_start..source_content_end];
            let editor_content_utf16_len = line.encode_utf16().count();
            lines.push(LineMap {
                source_start: bom_len + source_line_start,
                source_content_end: bom_len + source_content_end,
                source_terminator_end: bom_len + source_terminator_end,
                editor_utf16_start,
                editor_content_utf16_len,
                terminator: Some(terminator),
            });
            editor_text.push_str(line);
            editor_text.push('\n');
            editor_utf16_start += editor_content_utf16_len + 1;
            terminators.push(terminator);
            source_line_start = source_terminator_end;
            at = source_terminator_end;
        }

        let last = &body[source_line_start..];
        let editor_content_utf16_len = last.encode_utf16().count();
        lines.push(LineMap {
            source_start: bom_len + source_line_start,
            source_content_end: source.len(),
            source_terminator_end: source.len(),
            editor_utf16_start,
            editor_content_utf16_len,
            terminator: None,
        });
        editor_text.push_str(last);
        editor_utf16_start += editor_content_utf16_len;

        let dominant = dominant_ending(&terminators);
        let revision_hash = blake3::hash(source.as_bytes()).to_hex().to_string();
        Ok(Self {
            source,
            editor_text,
            lines,
            terminators,
            dominant,
            bom_len,
            revision_hash,
            editor_utf16_len: editor_utf16_start,
        })
    }

    /// Text for the editor. Line endings are LF and the BOM is omitted.
    pub fn editor_text(&self) -> &str {
        &self.editor_text
    }

    pub fn source_text(&self) -> &str {
        &self.source
    }

    pub fn has_bom(&self) -> bool {
        self.bom_len != 0
    }

    pub fn revision_hash(&self) -> &str {
        &self.revision_hash
    }

    pub fn line_terminators(&self) -> &[LineTerminator] {
        &self.terminators
    }

    pub fn dominant_terminator(&self) -> LineTerminator {
        self.dominant
    }

    pub fn editor_utf16_len(&self) -> usize {
        self.editor_utf16_len
    }

    /// Converts an absolute editor UTF-16 offset to an exact source byte boundary.
    pub fn source_byte_from_editor_utf16(&self, position: usize) -> Result<usize, OffsetMapError> {
        if position > self.editor_utf16_len {
            return Err(OffsetMapError::OutOfBounds);
        }
        let index = self
            .lines
            .partition_point(|line| line.editor_utf16_start <= position)
            .saturating_sub(1);
        let line = &self.lines[index];
        let local = position - line.editor_utf16_start;
        if local <= line.editor_content_utf16_len {
            let content = &self.source[line.source_start..line.source_content_end];
            let mut units = 0usize;
            let mut bytes = 0usize;
            for ch in content.chars() {
                if units == local {
                    return Ok(line.source_start + bytes);
                }
                units += ch.len_utf16();
                bytes += ch.len_utf8();
                if units > local {
                    return Err(OffsetMapError::NotCharacterBoundary);
                }
            }
            if units == local {
                return Ok(line.source_content_end);
            }
            return Err(OffsetMapError::NotCharacterBoundary);
        }
        if line.terminator.is_some() && local == line.editor_content_utf16_len + 1 {
            return Ok(line.source_terminator_end);
        }
        Err(OffsetMapError::OutOfBounds)
    }

    /// Converts an exact source byte boundary to an absolute editor UTF-16 offset.
    pub fn editor_utf16_from_source_byte(&self, offset: usize) -> Result<usize, OffsetMapError> {
        if offset > self.source.len() {
            return Err(OffsetMapError::OutOfBounds);
        }
        if self.bom_len != 0 && offset < self.bom_len {
            return Err(OffsetMapError::InsideBom);
        }
        let index = self
            .lines
            .partition_point(|line| line.source_start <= offset)
            .saturating_sub(1);
        let line = &self.lines[index];
        if offset <= line.source_content_end {
            let content = &self.source[line.source_start..line.source_content_end];
            let local_byte = offset - line.source_start;
            let mut units = 0usize;
            for (byte, ch) in content.char_indices() {
                if byte == local_byte {
                    return Ok(line.editor_utf16_start + units);
                }
                if byte > local_byte {
                    break;
                }
                units += ch.len_utf16();
            }
            if local_byte == content.len() {
                return Ok(line.editor_utf16_start + line.editor_content_utf16_len);
            }
            return Err(OffsetMapError::NotCharacterBoundary);
        }
        if offset < line.source_terminator_end {
            return if line.terminator == Some(LineTerminator::CrLf) {
                Err(OffsetMapError::InsideCrLf)
            } else {
                Err(OffsetMapError::NotCharacterBoundary)
            };
        }
        if offset == line.source_terminator_end {
            return Ok(line.editor_utf16_start + line.editor_content_utf16_len + 1);
        }
        Err(OffsetMapError::OutOfBounds)
    }

    /// Applies an editor range while retaining every untouched source byte. New line
    /// breaks use the file's dominant terminator; ties and files without breaks use LF.
    /// Beside a lone CR a break may be spelled otherwise, so that it stays a break.
    pub fn apply_editor_edit(
        &self,
        range: Range<usize>,
        inserted: &str,
    ) -> Result<String, OffsetMapError> {
        if range.start > range.end {
            return Err(OffsetMapError::ReversedRange);
        }
        let start = self.source_byte_from_editor_utf16(range.start)?;
        let end = self.source_byte_from_editor_utf16(range.end)?;
        Ok(self.splice(&[(start..end, inserted)]))
    }

    /// Applies one CodeMirror transaction. Its ranges are all expressed against this
    /// immutable map's revision, so changes are checked together before any is written.
    pub fn apply_editor_edits(&self, edits: &[SourceEdit]) -> Result<String, OffsetMapError> {
        let mut ordered = edits.to_vec();
        ordered.sort_by_key(|edit| (edit.from, edit.to));
        for edit in &ordered {
            if edit.from > edit.to {
                return Err(OffsetMapError::ReversedRange);
            }
        }
        for pair in ordered.windows(2) {
            if pair[0].to > pair[1].from || pair[0].from == pair[1].from && pair[0].to == pair[1].to
            {
                return Err(OffsetMapError::ReversedRange);
            }
        }

        let mut changes = Vec::with_capacity(ordered.len());
        for edit in &ordered {
            let start = self.source_byte_from_editor_utf16(edit.from as usize)?;
            let end = self.source_byte_from_editor_utf16(edit.to as usize)?;
            changes.push((start..end, edit.insert.as_str()));
        }
        Ok(self.splice(&changes))
    }

    /// Writes the changes, given as ascending source byte ranges that do not overlap, in
    /// one pass from the start, so that every place where two pieces meet is checked.
    fn splice(&self, changes: &[(Range<usize>, &str)]) -> String {
        let mut output = String::with_capacity(self.source.len());
        let mut at = 0;
        for (range, inserted) in changes {
            push_apart(&mut output, &self.source[at..range.start]);
            let normalized = inserted.replace("\r\n", "\n").replace('\r', "\n");
            let mut replacement = normalized.replace('\n', self.dominant.text());
            // After a lone CR, new LFs are written as CRs: that keeps the old break as it is.
            if output.ends_with('\r') {
                let breaks = replacement.len() - replacement.trim_start_matches('\n').len();
                replacement.replace_range(..breaks, &"\r".repeat(breaks));
            }
            output.push_str(&replacement);
            at = range.end;
        }
        push_apart(&mut output, &self.source[at..]);
        output
    }

    /// Applies an edit described by byte offsets into the exact source revision. Both
    /// boundaries must map to editor positions, so UTF-8 interiors and the middle of a
    /// CRLF pair are rejected before any bytes are changed.
    pub fn apply_source_edit(
        &self,
        range: Range<usize>,
        inserted: &str,
    ) -> Result<String, OffsetMapError> {
        if range.start > range.end {
            return Err(OffsetMapError::ReversedRange);
        }
        let start = self.editor_utf16_from_source_byte(range.start)?;
        let end = self.editor_utf16_from_source_byte(range.end)?;
        self.apply_editor_edit(start..end, inserted)
    }

    /// Explicitly normalizes all line endings to LF while preserving a UTF-8 BOM.
    pub fn normalize_to_lf(&self) -> String {
        let mut output = String::with_capacity(self.editor_text.len() + self.bom_len);
        if self.has_bom() {
            output.push('\u{feff}');
        }
        output.push_str(&self.editor_text);
        output
    }
}

/// Appends a stretch of untouched source. A CR before it and an LF at its start were two
/// line breaks, or an edit has left them as two: an LF between them keeps them from being
/// read as one CRLF, without touching either.
fn push_apart(output: &mut String, untouched: &str) {
    if output.ends_with('\r') && untouched.starts_with('\n') {
        output.push('\n');
    }
    output.push_str(untouched);
}

fn dominant_ending(terminators: &[LineTerminator]) -> LineTerminator {
    let mut counts = [0usize; 3];
    for terminator in terminators {
        counts[match terminator {
            LineTerminator::Lf => 0,
            LineTerminator::CrLf => 1,
            LineTerminator::Cr => 2,
        }] += 1;
    }
    if counts[1] > counts[0] && counts[1] > counts[2] {
        LineTerminator::CrLf
    } else if counts[2] > counts[0] && counts[2] > counts[1] {
        LineTerminator::Cr
    } else {
        LineTerminator::Lf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_mixed_line_endings_and_preserves_untouched_bytes() {
        let source = b"one\r\ntwo\nthree\r";
        let map = SourceOffsetMap::new(source).unwrap();
        assert_eq!(map.editor_text(), "one\ntwo\nthree\n");
        assert_eq!(
            map.line_terminators(),
            &[LineTerminator::CrLf, LineTerminator::Lf, LineTerminator::Cr]
        );
        assert_eq!(map.dominant_terminator(), LineTerminator::Lf);
        let start = map.editor_text().find("two").unwrap();
        let updated = map
            .apply_editor_edit(start..start + 3, "second\nline")
            .unwrap();
        assert_eq!(updated, "one\r\nsecond\nline\nthree\r");
    }

    #[test]
    fn rejects_offsets_inside_utf8_characters_surrogates_and_crlf() {
        let map = SourceOffsetMap::new("a😀\r\nb".as_bytes()).unwrap();
        assert_eq!(map.editor_text(), "a😀\nb");
        assert_eq!(
            map.source_byte_from_editor_utf16(2),
            Err(OffsetMapError::NotCharacterBoundary)
        );
        assert_eq!(
            map.editor_utf16_from_source_byte(2),
            Err(OffsetMapError::NotCharacterBoundary)
        );
        assert_eq!(
            map.editor_utf16_from_source_byte(6),
            Err(OffsetMapError::InsideCrLf)
        );
    }

    #[test]
    fn bom_round_trips_and_normalization_is_explicit() {
        let map = SourceOffsetMap::new(b"\xef\xbb\xbfone\r\ntwo\r").unwrap();
        assert!(map.has_bom());
        assert_eq!(map.editor_text(), "one\ntwo\n");
        assert_eq!(map.source_byte_from_editor_utf16(0), Ok(3));
        assert_eq!(
            map.editor_utf16_from_source_byte(1),
            Err(OffsetMapError::InsideBom)
        );
        assert_eq!(map.normalize_to_lf(), "\u{feff}one\ntwo\n");
        assert_eq!(
            map.apply_editor_edit(0..0, "start\n").unwrap(),
            "\u{feff}start\none\r\ntwo\r"
        );
    }

    #[test]
    fn rejects_invalid_utf8_and_uses_lf_on_ties() {
        assert!(matches!(
            SourceOffsetMap::new(&[0xff]),
            Err(OffsetMapError::InvalidUtf8)
        ));
        let map = SourceOffsetMap::new(b"a\r\nb\n").unwrap();
        assert_eq!(map.dominant_terminator(), LineTerminator::Lf);
    }

    #[test]
    fn source_byte_edits_validate_boundaries_and_preserve_bom_and_endings() {
        let map = SourceOffsetMap::new("\u{feff}a\r\nb😀\r\nc\r".as_bytes()).unwrap();
        assert_eq!(
            map.apply_source_edit(3..4, "word\nnext").unwrap(),
            "\u{feff}word\r\nnext\r\nb😀\r\nc\r"
        );
        assert_eq!(
            map.apply_source_edit(5..5, "x"),
            Err(OffsetMapError::InsideCrLf)
        );
        assert_eq!(
            map.apply_source_edit(8..9, "x"),
            Err(OffsetMapError::NotCharacterBoundary)
        );
    }

    #[test]
    fn transaction_edits_and_later_revisions_preserve_untouched_terminators() {
        let original = "\u{feff}alpha\r\nbeta\ncharlie\r";
        let first = SourceOffsetMap::new(original.as_bytes()).unwrap();
        let first_hash = first.revision_hash().to_string();
        let after_transaction = first
            .apply_editor_edits(&[
                SourceEdit {
                    from: 0,
                    to: 5,
                    insert: "ALPHA".into(),
                },
                SourceEdit {
                    from: 11,
                    to: 18,
                    insert: "Charlie".into(),
                },
            ])
            .unwrap();
        assert_eq!(after_transaction, "\u{feff}ALPHA\r\nbeta\nCharlie\r");
        assert_eq!(first.source_text(), original);
        assert_eq!(first.revision_hash(), first_hash);

        let next_revision = SourceOffsetMap::new(after_transaction.as_bytes()).unwrap();
        let after_multiline_edit = next_revision
            .apply_editor_edits(&[SourceEdit {
                from: 6,
                to: 10,
                insert: "B\nB2".into(),
            }])
            .unwrap();
        assert_eq!(after_multiline_edit, "\u{feff}ALPHA\r\nB\nB2\nCharlie\r");

        let final_map = SourceOffsetMap::new(after_multiline_edit.as_bytes()).unwrap();
        let final_source = final_map
            .apply_editor_edits(&[SourceEdit {
                from: 11,
                to: 18,
                insert: "CHARLIE".into(),
            }])
            .unwrap();
        assert_eq!(final_source, "\u{feff}ALPHA\r\nB\nB2\nCHARLIE\r");
    }

    #[test]
    fn an_edit_beside_a_lone_cr_never_joins_two_line_breaks_into_one() {
        let apply = |source: &str, edits: &[(u32, u32, &str)]| {
            let edits: Vec<SourceEdit> = edits
                .iter()
                .map(|&(from, to, insert)| SourceEdit {
                    from,
                    to,
                    insert: insert.into(),
                })
                .collect();
            SourceOffsetMap::new(source.as_bytes())
                .unwrap()
                .apply_editor_edits(&edits)
                .unwrap()
        };
        // A new break after a lone CR is written as a CR, so the two stay apart.
        assert_eq!(apply("\n\r", &[(2, 2, "\nz")]), "\n\r\rz");
        assert_eq!(apply("\u{feff}\n\r", &[(2, 2, "\n")]), "\u{feff}\n\r\r");
        // Taking the text away from between a CR and an LF keeps both bytes.
        assert_eq!(apply("a\rb\nc", &[(2, 3, "")]), "a\r\n\nc");
        assert_eq!(apply("a\rb\nc", &[(2, 3, "\n")]), "a\r\r\n\nc");
        // Also when the two sides of the join come from two edits of one transaction.
        assert_eq!(apply("\rx\n", &[(0, 1, ""), (1, 2, "")]), "\n");
        // A new CR before an LF that stays.
        assert_eq!(apply("\r\rb\n", &[(2, 3, "x\n")]), "\r\rx\r\n\n");
    }

    #[test]
    fn every_small_edit_keeps_the_editor_text_and_the_untouched_bytes() {
        let lf = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
        let tokens = ["a", "\n", "\r", "\r\n"];
        let mut sources = vec![String::new()];
        let mut from = 0;
        for _ in 0..5 {
            let to = sources.len();
            for at in from..to {
                for token in tokens {
                    let next = format!("{}{token}", sources[at]);
                    sources.push(next);
                }
            }
            from = to;
        }
        for source in &sources {
            let map = SourceOffsetMap::new(source.as_bytes()).unwrap();
            let shown = map.editor_text();
            for start in 0..=shown.len() {
                for end in start..=shown.len() {
                    let head = map.source_byte_from_editor_utf16(start).unwrap();
                    let tail = map.source_byte_from_editor_utf16(end).unwrap();
                    for insert in ["", "z", "\n", "\nz", "z\n", "\n\n"] {
                        let out = map.apply_editor_edit(start..end, insert).unwrap();
                        let want = format!("{}{insert}{}", &shown[..start], &shown[end..]);
                        let case = format!("{source:?} {start}..{end} {insert:?} -> {out:?}");
                        assert_eq!(lf(&out), want, "{case}");
                        assert!(out.starts_with(&source[..head]), "{case}");
                        assert!(out.ends_with(&source[tail..]), "{case}");
                    }
                }
            }
        }
    }
}
