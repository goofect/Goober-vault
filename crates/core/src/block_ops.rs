//! Revision-checked block moves. Plans are dry runs; commit journals the destination,
//! referrer rewrites, and source removal so recovery can always roll forward.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::catalog::{BlockFingerprint, Catalog};
use crate::index::{BlockRef, IndexReader};
use crate::markdown::{Analysis, Block, LinkSpan, analyze, link_spans};
use crate::note::{Revision, write_atomic};
use crate::source_offset::{LineTerminator, SourceOffsetMap};
use crate::vault::{Vault, is_note};
use crate::{Error, Result};

const JOURNAL_VERSION: u32 = 1;
const JOURNAL_PREFIX: &str = "block-move-";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", content = "target", rename_all = "snake_case")]
pub enum BlockMovePosition {
    After(BlockRef),
    EndOfNote,
    UnderHeading(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockMoveDestination {
    pub note: String,
    pub position: BlockMovePosition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockMoveReferrer {
    pub note: String,
    pub revision: Revision,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockMovePlanSummary {
    pub move_id: String,
    pub source: BlockRef,
    pub destination: BlockMoveDestination,
    pub source_revision: Revision,
    pub destination_revision: Revision,
    pub anchor: String,
    pub will_make_portable: bool,
    pub referrers: Vec<BlockMoveReferrer>,
}

#[derive(Debug)]
pub struct BlockMovePlan {
    pub summary: BlockMovePlanSummary,
    journal: MoveJournal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockExtractPlanSummary {
    pub move_id: String,
    pub source: BlockRef,
    pub destination: String,
    pub title: String,
    pub source_revision: Revision,
    pub referrers: Vec<BlockMoveReferrer>,
}

#[derive(Debug)]
pub struct BlockExtractPlan {
    pub summary: BlockExtractPlanSummary,
    journal: MoveJournal,
}

#[derive(Debug, Clone)]
pub struct BlockExtractRequest {
    pub source: BlockRef,
    pub destination: String,
    pub title: String,
    pub skeleton: String,
    pub expected_source: Revision,
}

impl MoveJournal {
    /// Every authored anchor that moves with the block.
    fn moved_anchors(&self) -> Vec<String> {
        self.source_anchor
            .iter()
            .chain(
                self.children
                    .iter()
                    .filter_map(|child| child.anchor.as_ref()),
            )
            .cloned()
            .collect()
    }
}

impl BlockMovePlan {
    pub(crate) fn moved_anchors(&self) -> Vec<String> {
        self.journal.moved_anchors()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BlockMoveState {
    Completed,
    Incomplete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SkippedBlockReferrer {
    pub note: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockMoveReport {
    pub move_id: String,
    pub state: BlockMoveState,
    pub source: String,
    pub destination: String,
    pub anchor: String,
    pub source_revision: Option<Revision>,
    pub destination_revision: Option<Revision>,
    pub rewritten_notes: Vec<String>,
    pub skipped_referrers: Vec<SkippedBlockReferrer>,
    pub pending_notes: Vec<String>,
    /// A background index-based sweep still needs to check for links the plan did not see.
    pub sweep_pending: bool,
    /// Why the sweep could not query the index or finish publishing its scan.
    pub sweep_error: Option<String>,
    /// The Markdown move is complete, but its catalog identity update still needs retry.
    /// `identity_error` explains the warning when one is available.
    pub catalog_pending: bool,
    pub identity_error: Option<String>,
    /// Hashes for notes written during this invocation. `rewritten_notes` also lists prior
    /// writes from this move; the session uses this subset for write event attribution.
    #[serde(skip)]
    #[ts(skip)]
    pub(crate) written_hashes: std::collections::BTreeMap<String, String>,
    /// Notes newly rewritten by the asynchronous sweep, for session event accounting.
    #[serde(skip)]
    #[ts(skip)]
    pub(crate) sweep_written_hashes: std::collections::BTreeMap<String, String>,
}

/// A note Finish would change that is no longer what the journal saw.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockMoveChangedNote {
    pub note: String,
    /// Its current content hash, empty when it cannot be read. Passing it back confirms it.
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
// One value per button press, never stored in bulk.
#[allow(clippy::large_enum_variant)]
pub enum BlockMoveFinish {
    Finished { report: BlockMoveReport },
    Changed { notes: Vec<BlockMoveChangedNote> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct IncompleteBlockMove {
    pub move_id: String,
    pub source: String,
    pub destination: String,
    pub anchor: String,
    pub reason: String,
    pub pending_notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NoteRewrite {
    note: String,
    before_hash: String,
    after_hash: String,
    after: String,
    done: bool,
    skipped: Option<String>,
}

/// A block nested inside the moved one: it changes notes with it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct MovedChild {
    block_id: String,
    fingerprint: BlockFingerprint,
    /// Its primary authored anchor, whose referrers are rewritten too.
    anchor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExtractedHeading {
    source: String,
    destination: String,
}

#[derive(Clone)]
struct ExtractedLinkContext {
    source_note: String,
    destination: String,
    anchors: Vec<String>,
    headings: Vec<ExtractedHeading>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MoveJournal {
    version: u32,
    move_id: String,
    source: String,
    source_block_id: String,
    destination: String,
    anchor: String,
    source_anchor: Option<String>,
    will_make_portable: bool,
    source_fingerprint: BlockFingerprint,
    /// The moved block's exact text. Empty in journals written before it was recorded.
    #[serde(default)]
    source_block_hash: String,
    /// In document order.
    #[serde(default)]
    children: Vec<MovedChild>,
    destination_before_hash: String,
    destination_after_hash: String,
    destination_after: String,
    destination_written: bool,
    #[serde(default)]
    destination_create_only: bool,
    #[serde(default)]
    extracted_headings: Vec<ExtractedHeading>,
    #[serde(default)]
    extracted_content_start: Option<usize>,
    #[serde(default)]
    keep_source_heading: bool,
    source_before_hash: String,
    source_after_refs_hash: String,
    source_after_refs: String,
    source_after_remove_hash: String,
    source_after_remove: String,
    source_refs_written: bool,
    source_refs_skipped: Option<String>,
    source_removed: bool,
    identity_transitioned: bool,
    identity_error: Option<String>,
    #[serde(default)]
    identity_attempts: u32,
    referrers: Vec<NoteRewrite>,
    #[serde(default)]
    sweep_pending: bool,
    #[serde(default)]
    sweep_error: Option<String>,
    #[serde(default)]
    sweep_referrers: Vec<NoteRewrite>,
}

struct SelectedBlock {
    analysis: Analysis,
    fingerprints: Vec<BlockFingerprint>,
    ordinal: usize,
}

#[derive(Clone)]
struct LinkPatch {
    range: Range<usize>,
    replacement: String,
}

fn io_error(path: &Path, source: io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

fn line_table(source: &str) -> Vec<(usize, usize, usize)> {
    let bytes = source.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        let ending = match bytes[at] {
            b'\n' => 1,
            b'\r' if bytes.get(at + 1) == Some(&b'\n') => 2,
            b'\r' => 1,
            _ => 0,
        };
        if ending == 0 {
            at += 1;
            continue;
        }
        lines.push((start, at, at + ending));
        at += ending;
        start = at;
    }
    lines.push((start, source.len(), source.len()));
    lines
}

fn select_block(
    path: &str,
    source: &str,
    catalog: &Catalog,
    block_id: &str,
) -> Result<SelectedBlock> {
    let analysis = analyze(source);
    let fingerprints = crate::metadata::block_fingerprints(path, source, &analysis);
    let ids = catalog.identities_or_provisional(&fingerprints)?;
    let wanted = catalog.resolve_identity(block_id)?;
    let mut found = None;
    for (ordinal, id) in ids.iter().enumerate() {
        if catalog.resolve_identity(id)? == wanted {
            if found.is_some() {
                return Err(Error::BlockAmbiguous(
                    "the selected block identity is ambiguous in this note".into(),
                ));
            }
            found = Some(ordinal);
        }
    }
    let ordinal = found.ok_or_else(|| {
        Error::BlockGone("the selected block is no longer present in this revision".into())
    })?;
    Ok(SelectedBlock {
        analysis,
        fingerprints,
        ordinal,
    })
}

/// Ordinals of the blocks nested inside `root`, in document order.
fn descendants(analysis: &Analysis, root: usize) -> Vec<usize> {
    let mut inside = vec![false; analysis.blocks.len()];
    let mut found = Vec::new();
    for (ordinal, block) in analysis.blocks.iter().enumerate() {
        if let Some(parent) = block.parent_ordinal
            && (parent as usize == root || inside.get(parent as usize) == Some(&true))
        {
            inside[ordinal] = true;
            found.push(ordinal);
        }
    }
    found
}

fn primary_anchor(block: &Block) -> Option<&str> {
    (block.anchor_status == Some(crate::markdown::AnchorStatus::Primary))
        .then_some(block.anchor.as_deref())
        .flatten()
}

/// The indexed notes that link to any of these anchors.
pub(crate) fn indexed_referrers(
    reader: &IndexReader,
    vault: &Vault,
    source_note: &str,
    anchors: &[String],
) -> Result<std::collections::BTreeMap<String, Revision>> {
    let mut notes = std::collections::BTreeMap::new();
    for anchor in anchors {
        for referrer in reader.block_referrers(vault, source_note, anchor)? {
            notes.insert(referrer.note, referrer.revision);
        }
    }
    Ok(notes)
}

fn block_span(
    source: &str,
    block: &Block,
    include_standalone_anchor: bool,
) -> Result<Range<usize>> {
    let lines = line_table(source);
    let last_index = (block.line_end as usize)
        .checked_sub(1)
        .ok_or_else(|| Error::UnsafePatch("block end line is outside the source".into()))?;
    let last = lines
        .get(last_index)
        .ok_or_else(|| Error::UnsafePatch("block end line is outside the source".into()))?;
    let mut end = last.2;
    if include_standalone_anchor && let Some(anchor) = block.anchor.as_deref() {
        let mut index = last_index + 1;
        while let Some((start, line_end, after)) = lines.get(index).copied() {
            let text = source.get(start..line_end).unwrap_or("").trim();
            if text.is_empty() {
                index += 1;
                continue;
            }
            if text.eq_ignore_ascii_case(&format!("^{anchor}")) {
                end = after;
            }
            break;
        }
    }
    Ok(block.byte_start as usize..end)
}

/// The bytes to delete when a block leaves a note: its span, plus the blank lines that
/// followed it when it was set off by a blank line (or began the note), so a move leaves
/// one blank line between its neighbours and not two.
fn removal_range(source: &str, span: &Range<usize>) -> Range<usize> {
    let lines = line_table(source);
    let Some(index) = lines.iter().position(|(start, _, _)| *start == span.start) else {
        return span.clone();
    };
    let blank = |(start, end, _): &(usize, usize, usize)| source[*start..*end].trim().is_empty();
    if index != 0 && !blank(&lines[index - 1]) {
        return span.clone();
    }
    let mut end = span.end;
    for line in lines.iter().filter(|(start, _, _)| *start >= span.end) {
        if !blank(line) || line.2 == line.0 {
            break;
        }
        end = line.2;
    }
    let mut start = span.start;
    if end >= source.len() {
        // The last block of the note: take the blank lines that set it off as well, so the
        // note does not end in a stray blank line.
        for line in lines[..index].iter().rev() {
            if !blank(line) {
                break;
            }
            start = line.0;
        }
    }
    start..end
}

fn line_ending_text(map: &SourceOffsetMap) -> &'static str {
    match map.dominant_terminator() {
        LineTerminator::Lf => "\n",
        LineTerminator::CrLf => "\r\n",
        LineTerminator::Cr => "\r",
    }
}

fn block_fragment(
    source: &str,
    span: Range<usize>,
    analysis: &Analysis,
    block: &Block,
    anchor: &str,
    newline: &str,
) -> Result<String> {
    let span_start = span.start;
    let mut fragment = source
        .get(span)
        .ok_or_else(|| Error::UnsafePatch("block source range is invalid".into()))?
        .trim_end_matches(['\r', '\n'])
        .to_string();
    if block.anchor.is_some() {
        return Ok(fragment);
    }
    match block.kind {
        "paragraph" | "list_item" => {
            // On the item's own last line, not on a nested item's line inside the fragment.
            let line = crate::metadata::anchor_line(source, analysis, block) as usize;
            let at = line_table(source)
                .get(line.saturating_sub(1))
                .map(|(_, end, _)| end.saturating_sub(span_start))
                .filter(|at| *at <= fragment.len() && fragment.is_char_boundary(*at))
                .unwrap_or(fragment.len());
            fragment.insert_str(at, &format!(" ^{anchor}"));
        }
        "quote" | "callout" | "table" | "code" => {
            fragment.push_str(&format!("{newline}{newline}^{anchor}"));
        }
        "heading" => {
            return Err(Error::BlockNotPortable(
                "headings cannot be moved as portable blocks".into(),
            ));
        }
        kind => {
            return Err(Error::BlockNotPortable(format!(
                "blocks of kind '{kind}' cannot be moved"
            )));
        }
    }
    Ok(fragment)
}

fn raw_link_parts(raw: &str, wiki: bool) -> Option<(String, String, bool)> {
    if wiki {
        let open = raw.find("[[")? + 2;
        let close = raw.rfind("]]")?;
        let inner = &raw[open..close];
        let target_end = inner.find('|').unwrap_or(inner.len());
        let target = &inner[..target_end];
        let hash = target.find('#')?;
        return Some((
            target[..hash].trim().to_string(),
            target[hash + 1..].to_string(),
            target.ends_with(".md") || target.ends_with(".MD"),
        ));
    }
    let open = raw.rfind("](")? + 2;
    let rest = &raw[open..];
    let trimmed = rest.trim_start();
    let angle = trimmed.starts_with('<');
    let url = if angle {
        &trimmed[1..trimmed.find('>')?]
    } else {
        let end = trimmed.find(|ch: char| ch.is_whitespace() || ch == ')')?;
        &trimmed[..end]
    };
    let hash = url.find('#')?;
    Some((
        url[..hash].to_string(),
        url[hash + 1..].to_string(),
        url[..hash].ends_with(".md") || url[..hash].ends_with(".MD"),
    ))
}

fn rewrite_link(raw: &str, wiki: bool, destination: &str, anchor: &str) -> Option<String> {
    if wiki {
        let open = raw.find("[[")? + 2;
        let close = raw.rfind("]]")?;
        let inner = &raw[open..close];
        let alias_at = inner.find('|').unwrap_or(inner.len());
        let old_target = &inner[..alias_at];
        let has_extension = old_target
            .split('#')
            .next()
            .is_some_and(|path| path.ends_with(".md") || path.ends_with(".MD"));
        let destination = if has_extension {
            destination.to_string()
        } else {
            destination
                .strip_suffix(".md")
                .or_else(|| destination.strip_suffix(".MD"))
                .unwrap_or(destination)
                .to_string()
        };
        return Some(format!(
            "{}{}#^{}{}{}",
            &raw[..open],
            destination,
            anchor,
            &inner[alias_at..],
            &raw[close..]
        ));
    }
    let open = raw.rfind("](")? + 2;
    let rest = &raw[open..];
    let lead = rest.len() - rest.trim_start().len();
    let trimmed = &rest[lead..];
    let angle = trimmed.starts_with('<');
    let url_start = open + lead + usize::from(angle);
    let url_end = if angle {
        url_start + trimmed[1..].find('>')?
    } else {
        url_start + trimmed.find(|ch: char| ch.is_whitespace() || ch == ')')?
    };
    let url = &raw[url_start..url_end];
    let hash = url.find('#')?;
    let old_path = &url[..hash];
    let destination = if old_path.ends_with(".md") || old_path.ends_with(".MD") {
        destination.to_string()
    } else {
        destination
            .strip_suffix(".md")
            .or_else(|| destination.strip_suffix(".MD"))
            .unwrap_or(destination)
            .to_string()
    };
    let destination = encode_markdown_path(&destination);
    Some(format!(
        "{}{}#^{}{}",
        &raw[..url_start],
        destination,
        anchor,
        &raw[url_end..]
    ))
}

fn encode_markdown_path(path: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[(byte >> 4) as usize]));
            encoded.push(char::from(HEX[(byte & 0x0f) as usize]));
        }
    }
    encoded
}

fn link_targets_block(
    vault: &Vault,
    note: &str,
    span: &LinkSpan,
    text: &str,
    source_note: &str,
    anchor: &str,
) -> bool {
    let Some(raw) = text.get(span.start..span.end) else {
        return false;
    };
    let Some((target_path, fragment, _)) = raw_link_parts(raw, span.wiki) else {
        return false;
    };
    if !fragment
        .strip_prefix('^')
        .is_some_and(|id| id.eq_ignore_ascii_case(anchor))
    {
        return false;
    }
    if target_path.is_empty() {
        return note == source_note;
    }
    vault
        .resolve_link(&crate::markdown::link_name(&target_path, span.kind))
        .is_some_and(|entry| entry.path == source_note)
}

/// Cheap test that a note can contain a link to this anchor at all. A link's fragment is
/// compared case-insensitively and never decoded, so a note without these bytes has no
/// matching link and need not be parsed.
fn mentions_anchor(text: &str, anchor: &str) -> bool {
    let needle = anchor.as_bytes();
    !needle.is_empty()
        && text
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

fn matching_link_patches(
    vault: &Vault,
    note: &str,
    text: &str,
    source_note: &str,
    destination: &str,
    anchors: &[String],
    excluded: Option<&Range<usize>>,
) -> Vec<LinkPatch> {
    if !anchors.iter().any(|anchor| mentions_anchor(text, anchor)) {
        return Vec::new();
    }
    link_spans(text)
        .into_iter()
        .filter(|span| {
            !excluded.is_some_and(|range| span.start >= range.start && span.end <= range.end)
        })
        .filter_map(|span| {
            let anchor = anchors
                .iter()
                .find(|anchor| link_targets_block(vault, note, &span, text, source_note, anchor))?;
            let raw = text.get(span.start..span.end)?;
            let replacement = rewrite_link(raw, span.wiki, destination, anchor)?;
            Some(LinkPatch {
                range: span.start..span.end,
                replacement,
            })
        })
        .collect()
}

fn link_targets_note(
    vault: &Vault,
    note: &str,
    span: &LinkSpan,
    text: &str,
    source_note: &str,
) -> bool {
    let Some(raw) = text.get(span.start..span.end) else {
        return false;
    };
    let Some((target, _, _)) = raw_link_parts(raw, span.wiki) else {
        return false;
    };
    if target.is_empty() {
        return note == source_note;
    }
    vault
        .resolve_link(&crate::markdown::link_name(&target, span.kind))
        .is_some_and(|entry| entry.path == source_note)
}

fn rewrite_note_path(raw: &str, wiki: bool, destination: &str) -> Option<String> {
    let (_, _, has_extension) = raw_link_parts(raw, wiki)?;
    let destination = if has_extension {
        destination.to_string()
    } else {
        destination
            .strip_suffix(".md")
            .or_else(|| destination.strip_suffix(".MD"))
            .unwrap_or(destination)
            .to_string()
    };
    if wiki {
        let start = raw.find("[[")? + 2;
        let end = raw.rfind("]] ").or_else(|| raw.rfind("]]"))?;
        let inner = &raw[start..end];
        let alias_at = inner.find('|').unwrap_or(inner.len());
        let target = &inner[..alias_at];
        let path_end = target.find('#').unwrap_or(target.len());
        Some(format!(
            "{}{}{}",
            &raw[..start],
            destination,
            &raw[start + path_end..]
        ))
    } else {
        let open = raw.rfind("](")? + 2;
        let rest = &raw[open..];
        let leading = rest.len() - rest.trim_start().len();
        let trimmed = &rest[leading..];
        let angle = trimmed.starts_with('<');
        let url_start = open + leading + usize::from(angle);
        let url = if angle {
            &trimmed[1..trimmed.find('>')?]
        } else {
            let end = trimmed.find(|ch: char| ch.is_whitespace() || ch == ')')?;
            &trimmed[..end]
        };
        let path_end = url.find('#').unwrap_or(url.len());
        let destination = encode_markdown_path(&destination);
        Some(format!(
            "{}{}{}",
            &raw[..url_start],
            destination,
            &raw[url_start + path_end..]
        ))
    }
}

fn rewrite_heading_link(
    raw: &str,
    wiki: bool,
    destination: &str,
    fragment: &str,
) -> Option<String> {
    let rewritten = rewrite_note_path(raw, wiki, destination)?;
    if wiki {
        let start = rewritten.find("[[")? + 2;
        let end = rewritten.rfind("]] ").or_else(|| rewritten.rfind("]]"))?;
        let inner = &rewritten[start..end];
        let alias_at = inner.find('|').unwrap_or(inner.len());
        let target = &inner[..alias_at];
        let hash = target.find('#')?;
        Some(format!(
            "{}{}#{}{}{}",
            &rewritten[..start],
            &target[..hash],
            fragment,
            &inner[alias_at..],
            &rewritten[end..]
        ))
    } else {
        let open = rewritten.rfind("](")? + 2;
        let rest = &rewritten[open..];
        let leading = rest.len() - rest.trim_start().len();
        let trimmed = &rest[leading..];
        let angle = trimmed.starts_with('<');
        let url_start = open + leading + usize::from(angle);
        let url = if angle {
            &trimmed[1..trimmed.find('>')?]
        } else {
            let end = trimmed.find(|ch: char| ch.is_whitespace() || ch == ')')?;
            &trimmed[..end]
        };
        let hash = url.find('#')?;
        let url_end = url_start + url.len();
        Some(format!(
            "{}{}#{}{}",
            &rewritten[..url_start],
            &url[..hash],
            fragment,
            &rewritten[url_end..]
        ))
    }
}

fn fragment_targets_heading(fragment: &str, heading: &ExtractedHeading) -> bool {
    !fragment.starts_with('^')
        && (fragment.eq_ignore_ascii_case(&heading.source)
            || heading
                .source
                .rsplit_once('#')
                .is_some_and(|(_, last)| fragment.eq_ignore_ascii_case(last)))
}

fn matching_extracted_link_patches(
    vault: &Vault,
    note: &str,
    text: &str,
    context: &ExtractedLinkContext,
    excluded: Option<&Range<usize>>,
) -> Vec<LinkPatch> {
    link_spans(text)
        .into_iter()
        .filter(|span| {
            !excluded.is_some_and(|range| span.start >= range.start && span.end <= range.end)
        })
        .filter_map(|span| {
            let raw = text.get(span.start..span.end)?;
            if !link_targets_note(vault, note, &span, text, &context.source_note) {
                return None;
            }
            let (_, fragment, _) = raw_link_parts(raw, span.wiki)?;
            let anchor = context.anchors.iter().find(|anchor| {
                fragment
                    .strip_prefix('^')
                    .is_some_and(|id| id.eq_ignore_ascii_case(anchor))
            });
            let replacement = if let Some(anchor) = anchor {
                rewrite_link(raw, span.wiki, &context.destination, anchor)?
            } else {
                let heading = context
                    .headings
                    .iter()
                    .find(|heading| fragment_targets_heading(&fragment, heading))?;
                rewrite_heading_link(raw, span.wiki, &context.destination, &heading.destination)?
            };
            Some(LinkPatch {
                range: span.start..span.end,
                replacement,
            })
        })
        .collect()
}

fn qualify_extracted_self_links(
    vault: &Vault,
    text: &str,
    context: &ExtractedLinkContext,
) -> Result<String> {
    let moved = matching_extracted_link_patches(vault, &context.source_note, text, context, None);
    let moved_text = apply_patches(text, &moved)?;
    let moved_spans = link_spans(&moved_text);
    let patches = moved_spans
        .into_iter()
        .filter_map(|span| {
            if !link_targets_note(
                vault,
                &context.source_note,
                &span,
                &moved_text,
                &context.source_note,
            ) {
                return None;
            }
            let raw = moved_text.get(span.start..span.end)?;
            Some(LinkPatch {
                range: span.start..span.end,
                replacement: rewrite_note_path(raw, span.wiki, &context.source_note)?,
            })
        })
        .collect::<Vec<_>>();
    apply_patches(&moved_text, &patches)
}

fn apply_patches(source: &str, patches: &[LinkPatch]) -> Result<String> {
    let mut patches = patches.to_vec();
    patches.sort_by_key(|patch| std::cmp::Reverse(patch.range.start));
    let mut edited = source.to_string();
    for patch in patches {
        let offsets = SourceOffsetMap::new(edited.as_bytes())
            .map_err(|error| Error::UnsafePatch(error.to_string()))?;
        edited = offsets
            .apply_source_edit(patch.range, &patch.replacement)
            .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    }
    Ok(edited)
}

fn shift_before(position: usize, patches: &[LinkPatch]) -> usize {
    let delta: isize = patches
        .iter()
        .filter(|patch| patch.range.end <= position)
        .map(|patch| {
            patch.replacement.len() as isize - (patch.range.end - patch.range.start) as isize
        })
        .sum();
    position.saturating_add_signed(delta)
}

fn line_break_count_at_end(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut index = bytes.len();
    let mut count = 0;
    while index > 0 {
        if bytes[index - 1] == b'\n' {
            count += 1;
            index -= 1;
            if index > 0 && bytes[index - 1] == b'\r' {
                index -= 1;
            }
        } else if bytes[index - 1] == b'\r' {
            count += 1;
            index -= 1;
        } else {
            break;
        }
    }
    count
}

fn line_break_count_at_start(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut count = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                count += 1;
                index += 1;
            }
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => {
                count += 1;
                index += 2;
            }
            b'\r' => {
                count += 1;
                index += 1;
            }
            _ => break,
        }
    }
    count
}

fn insert_block_text(source: &str, at: usize, fragment: &str, newline: &str) -> Result<String> {
    let before = source
        .get(..at)
        .ok_or_else(|| Error::UnsafePatch("destination insertion point is invalid".into()))?;
    let after = source
        .get(at..)
        .ok_or_else(|| Error::UnsafePatch("destination insertion point is invalid".into()))?;
    let body = before.trim_matches('\u{feff}');
    let prefix = if body.is_empty() {
        "".to_string()
    } else {
        match line_break_count_at_end(before) {
            0 => format!("{newline}{newline}"),
            1 => newline.to_string(),
            _ => String::new(),
        }
    };
    let suffix = if after.is_empty() {
        // A note that ended with a line break keeps ending with one; an empty note gets one.
        if body.is_empty() || line_break_count_at_end(before) > 0 {
            newline.to_string()
        } else {
            String::new()
        }
    } else {
        match line_break_count_at_start(after) {
            0 => format!("{newline}{newline}"),
            1 => newline.to_string(),
            _ => String::new(),
        }
    };
    let inserted = format!("{prefix}{fragment}{suffix}");
    let offsets = SourceOffsetMap::new(source.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    offsets
        .apply_source_edit(at..at, &inserted)
        .map_err(|error| Error::UnsafePatch(error.to_string()))
}

fn note_block_insertion(
    source: &str,
    analysis: &Analysis,
    catalog: &Catalog,
    destination: &BlockMoveDestination,
) -> Result<usize> {
    match &destination.position {
        BlockMovePosition::EndOfNote => Ok(source.len()),
        BlockMovePosition::After(reference) => {
            if reference.note != destination.note {
                return Err(Error::UnsafePatch(
                    "the after-block target must be in the destination note".into(),
                ));
            }
            let selected = select_block(&destination.note, source, catalog, &reference.block_id)?;
            let block = &selected.analysis.blocks[selected.ordinal];
            Ok(block_span(source, block, true)?.end)
        }
        BlockMovePosition::UnderHeading(path) => {
            let matches = analysis
                .blocks
                .iter()
                .enumerate()
                .filter(|(_, block)| {
                    block.kind == "heading" && block.heading_path.as_deref() == Some(path)
                })
                .collect::<Vec<_>>();
            let [(ordinal, heading)] = matches.as_slice() else {
                return Err(Error::UnsafePatch(if matches.is_empty() {
                    "destination heading was not found".into()
                } else {
                    "destination heading path is ambiguous".into()
                }));
            };
            let lines = line_table(source);
            let level = source
                .get(
                    lines[heading.line_start as usize - 1].0
                        ..lines[heading.line_start as usize - 1].1,
                )
                .unwrap_or("")
                .trim_start()
                .chars()
                .take_while(|ch| *ch == '#')
                .count();
            for block in analysis.blocks.iter().skip(ordinal + 1) {
                if block.kind == "heading" {
                    let line = &lines[block.line_start as usize - 1];
                    let other_level = source
                        .get(line.0..line.1)
                        .unwrap_or("")
                        .trim_start()
                        .chars()
                        .take_while(|ch| *ch == '#')
                        .count();
                    if other_level <= level {
                        return Ok(line.0);
                    }
                }
            }
            Ok(source.len())
        }
    }
}

fn atomic_journal_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::Catalog("move journal has no parent folder".into()))?;
    fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temporary = parent.join(format!(".move-{}.{}.tmp", std::process::id(), nanos));
    let result = (|| -> io::Result<()> {
        let mut file = File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|error| io_error(path, error))
}

fn journal_path(dir: &Path, move_id: &str) -> PathBuf {
    dir.join(format!("{JOURNAL_PREFIX}{move_id}.json"))
}

fn validate_journal_dir(root: &Path, dir: &Path) -> Result<()> {
    if !dir.is_absolute()
        || dir
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(Error::Catalog(
            "block move journal directory must be an absolute path outside the vault".into(),
        ));
    }
    let root = root.canonicalize().map_err(|source| Error::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let canonical_dir = if dir.exists() {
        dir.canonicalize().map_err(|source| Error::Io {
            path: dir.to_path_buf(),
            source,
        })?
    } else {
        let parent = dir
            .parent()
            .ok_or_else(|| Error::Catalog("block move journal directory has no parent".into()))?;
        let parent = parent.canonicalize().map_err(|source| Error::Io {
            path: parent.to_path_buf(),
            source,
        })?;
        parent.join(
            dir.file_name()
                .ok_or_else(|| Error::Catalog("block move journal directory has no name".into()))?,
        )
    };
    if canonical_dir.starts_with(&root) {
        return Err(Error::IndexInsideVault(canonical_dir));
    }
    Ok(())
}

fn validate_journal_paths(root: &Path, journal: &MoveJournal) -> Result<()> {
    for note in std::iter::once(&journal.source)
        .chain(std::iter::once(&journal.destination))
        .chain(journal.referrers.iter().map(|referrer| &referrer.note))
    {
        let relative = Path::new(note);
        if !is_note(relative)
            || !relative
                .components()
                .all(|component| matches!(component, std::path::Component::Normal(_)))
        {
            return Err(Error::Catalog(
                "block move journal contains an unsafe note path".into(),
            ));
        }
        let path = root.join(relative);
        if let Ok(canonical) = path.canonicalize()
            && !canonical.starts_with(root)
        {
            return Err(Error::Catalog(
                "block move journal escapes the vault".into(),
            ));
        }
        if let Some(parent) = path.parent()
            && let Ok(canonical_parent) = parent.canonicalize()
            && !canonical_parent.starts_with(root)
        {
            return Err(Error::Catalog(
                "block move journal escapes the vault".into(),
            ));
        }
    }
    Ok(())
}

fn save_journal(dir: &Path, journal: &MoveJournal) -> Result<()> {
    let path = journal_path(dir, &journal.move_id);
    let bytes = serde_json::to_vec_pretty(journal).map_err(|error| Error::Io {
        path: path.clone(),
        source: io::Error::other(error),
    })?;
    atomic_journal_write(&path, &bytes)
}

fn read_journals(dir: &Path) -> Result<Vec<(PathBuf, MoveJournal)>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(dir, error)),
    };
    let mut journals = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| io_error(dir, error))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(JOURNAL_PREFIX) || !name.ends_with(".json") {
            continue;
        }
        let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
        let journal: MoveJournal = serde_json::from_slice(&bytes).map_err(|error| Error::Io {
            path: path.clone(),
            source: io::Error::other(error),
        })?;
        if Uuid::parse_str(&journal.move_id).is_err() || journal_path(dir, &journal.move_id) != path
        {
            return Err(Error::Catalog("block move journal ID is invalid".into()));
        }
        if journal.version == JOURNAL_VERSION {
            journals.push((path, journal));
        }
    }
    journals.sort_by(|a, b| a.1.move_id.cmp(&b.1.move_id));
    Ok(journals)
}

fn disk_hash(root: &Path, note: &str) -> Option<String> {
    fs::read(root.join(note))
        .ok()
        .map(|bytes| blake3::hash(&bytes).to_hex().to_string())
}

fn create_only_hash(root: &Path, note: &str, expected_len: usize) -> Result<Option<String>> {
    create_only_hash_after_check(root, note, expected_len, || {})
}

fn create_only_hash_after_check(
    root: &Path,
    note: &str,
    expected_len: usize,
    after_check: impl FnOnce(),
) -> Result<Option<String>> {
    let (path, missing_parent) = validated_note_path(root, note)?;
    if missing_parent {
        return Ok(None);
    }
    let parent = open_note_parent(root, note)?;
    let name = Path::new(note)
        .file_name()
        .ok_or_else(|| Error::InvalidPath(note.to_string()))?;
    after_check();

    let file = match open_note_file_at(&parent, name) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(&path, error)),
    };
    let metadata = file.metadata().map_err(|error| io_error(&path, error))?;
    #[cfg(windows)]
    let is_reparse_point = {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    };
    #[cfg(not(windows))]
    let is_reparse_point = metadata.file_type().is_symlink();
    if is_reparse_point || !metadata.is_file() {
        return Err(Error::InvalidPath(note.to_string()));
    }
    if metadata.len() != expected_len as u64 {
        return Ok(Some(String::new()));
    }

    let mut bytes = Vec::with_capacity(expected_len);
    file.take(expected_len.saturating_add(1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&path, error))?;
    if bytes.len() != expected_len {
        return Ok(Some(String::new()));
    }
    let current_parent = open_note_parent(root, note)?;
    if !note_parents_match(&parent, &current_parent).map_err(|error| io_error(&path, error))? {
        return Err(Error::InvalidPath(note.to_string()));
    }
    Ok(Some(blake3::hash(&bytes).to_hex().to_string()))
}

fn write_revision(root: &Path, note: &str, text: &str, expected: &str) -> Result<bool> {
    let path = root.join(note);
    Ok(write_atomic(&path, text.as_bytes(), expected)
        .map_err(|error| io_error(&path, error))?
        .is_none())
}

fn write_revision_with_lock(
    root: &Path,
    note: &str,
    text: &str,
    expected: &str,
    save_lock: Option<&Mutex<()>>,
) -> Result<bool> {
    if let Some(save_lock) = save_lock {
        let _save = save_lock.lock().unwrap();
        write_revision(root, note, text, expected)
    } else {
        write_revision(root, note, text, expected)
    }
}

fn report_for(vault: &Vault, journal: &MoveJournal) -> BlockMoveReport {
    let mut rewritten_notes = journal
        .referrers
        .iter()
        .filter(|edit| edit.done)
        .map(|edit| edit.note.clone())
        .collect::<Vec<_>>();
    rewritten_notes.extend(
        journal
            .sweep_referrers
            .iter()
            .filter(|edit| edit.done)
            .map(|edit| edit.note.clone()),
    );
    if journal.destination_written
        && journal.destination_after_hash != journal.destination_before_hash
    {
        rewritten_notes.push(journal.destination.clone());
    }
    if journal.source_removed || journal.source_refs_written {
        rewritten_notes.push(journal.source.clone());
    }
    rewritten_notes.sort();
    rewritten_notes.dedup();
    let mut skipped_referrers = journal
        .referrers
        .iter()
        .filter_map(|edit| {
            edit.skipped.as_ref().map(|reason| SkippedBlockReferrer {
                note: edit.note.clone(),
                reason: reason.clone(),
            })
        })
        .collect::<Vec<_>>();
    skipped_referrers.extend(journal.sweep_referrers.iter().filter_map(|edit| {
        edit.skipped.as_ref().map(|reason| SkippedBlockReferrer {
            note: edit.note.clone(),
            reason: reason.clone(),
        })
    }));
    if !journal.source_removed {
        skipped_referrers.push(SkippedBlockReferrer {
            note: journal.source.clone(),
            reason: journal
                .source_refs_skipped
                .clone()
                .unwrap_or_else(|| "source changed after the destination commit".into()),
        });
    }
    let mut pending_notes = journal
        .referrers
        .iter()
        .filter(|edit| !edit.done)
        .map(|edit| edit.note.clone())
        .collect::<Vec<_>>();
    pending_notes.extend(
        journal
            .sweep_referrers
            .iter()
            .filter(|edit| !edit.done)
            .map(|edit| edit.note.clone()),
    );
    if !journal.source_removed {
        pending_notes.push(journal.source.clone());
    }
    pending_notes.sort();
    pending_notes.dedup();
    BlockMoveReport {
        move_id: journal.move_id.clone(),
        state: if journal.destination_written
            && journal.source_removed
            && journal.referrers.iter().all(|edit| edit.done)
        {
            BlockMoveState::Completed
        } else {
            BlockMoveState::Incomplete
        },
        source: journal.source.clone(),
        destination: journal.destination.clone(),
        anchor: journal.anchor.clone(),
        source_revision: vault
            .read_note(&journal.source)
            .ok()
            .map(|file| file.revision),
        destination_revision: vault
            .read_note(&journal.destination)
            .ok()
            .map(|file| file.revision),
        rewritten_notes,
        skipped_referrers,
        pending_notes,
        sweep_pending: journal.sweep_pending,
        sweep_error: journal.sweep_error.clone(),
        catalog_pending: !journal.identity_transitioned,
        identity_error: journal.identity_error.clone(),
        written_hashes: std::collections::BTreeMap::new(),
        sweep_written_hashes: std::collections::BTreeMap::new(),
    }
}

/// Each moved block's ID with its fingerprint in the source and in the destination.
fn moved_fingerprints(
    root: &Path,
    journal: &MoveJournal,
) -> Result<Vec<(String, BlockFingerprint, BlockFingerprint)>> {
    let path = root.join(&journal.destination);
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| Error::InvalidEncoding(journal.destination.clone()))?;
    let analysis = analyze(text);
    let anchored = |anchor: &str| {
        let matches = analysis
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| {
                primary_anchor(block).is_some_and(|found| found.eq_ignore_ascii_case(anchor))
            })
            .map(|(ordinal, _)| ordinal)
            .collect::<Vec<_>>();
        match matches.as_slice() {
            [ordinal] => Ok(*ordinal),
            _ => Err(Error::UnsafePatch(
                "the destination does not contain exactly one primary moved-block anchor".into(),
            )),
        }
    };
    let top = anchored(&journal.anchor)?;
    let nested = descendants(&analysis, top)
        .into_iter()
        .filter(|ordinal| {
            journal
                .extracted_content_start
                .is_none_or(|start| analysis.blocks[*ordinal].byte_start as usize >= start)
        })
        .collect::<Vec<_>>();
    let fingerprints = crate::metadata::block_fingerprints(&journal.destination, text, &analysis);
    let fingerprint = |ordinal: usize| {
        fingerprints
            .get(ordinal)
            .cloned()
            .ok_or_else(|| Error::UnsafePatch("moved block fingerprint is missing".into()))
    };
    let mut moved = vec![(
        journal.source_block_id.clone(),
        journal.source_fingerprint.clone(),
        fingerprint(top)?,
    )];
    for (position, child) in journal.children.iter().enumerate() {
        let ordinal = match child.anchor.as_deref() {
            Some(anchor) => anchored(anchor)?,
            None => *nested.get(position).ok_or_else(|| {
                Error::UnsafePatch("a nested block is missing from the destination".into())
            })?,
        };
        moved.push((
            child.block_id.clone(),
            child.fingerprint.clone(),
            fingerprint(ordinal)?,
        ));
    }
    Ok(moved)
}

fn record_identity_transition(root: &Path, catalog: &Catalog, journal: &MoveJournal) -> Result<()> {
    catalog.refresh()?;
    for (block_id, from, to) in moved_fingerprints(root, journal)? {
        let source = match catalog.identity_for(&from)? {
            Some(id) => Some(catalog.resolve_identity(&id)?),
            None => None,
        };
        let destination = match catalog.identity_for(&to)? {
            Some(id) => Some(catalog.resolve_identity(&id)?),
            None => None,
        };
        let canonical_block_id = catalog.resolve_identity(&block_id)?;
        if journal.keep_source_heading
            && block_id == journal.source_block_id
            && source.as_ref().is_some_and(|id| id != &canonical_block_id)
            && destination.as_ref() == Some(&canonical_block_id)
        {
            continue;
        }
        let identity = match (source, destination) {
            // Already recorded, by an earlier attempt or by the destination itself.
            (None, Some(destination)) => destination,
            (source, destination) => {
                let source = match source {
                    Some(id) => id,
                    None => catalog.mint_identity(&from)?,
                };
                if let Some(destination) = destination.filter(|found| *found != source) {
                    catalog.add_alias(&destination, &source)?;
                }
                // Always, so a source copy left behind (D131) no longer holds the identity.
                catalog.transition_identity(&source, &from, &to)?;
                source
            }
        };
        if catalog.resolve_identity(&block_id)? != identity {
            catalog.add_alias(&block_id, &identity)?;
        }
    }
    if journal.keep_source_heading {
        catalog.mint_identity(&journal.source_fingerprint)?;
    }
    Ok(())
}

fn destination_has_anchor(root: &Path, journal: &MoveJournal) -> bool {
    fs::read_to_string(root.join(&journal.destination))
        .ok()
        .is_some_and(|text| {
            analyze(&text).blocks.iter().any(|block| {
                block.anchor_status == Some(crate::markdown::AnchorStatus::Primary)
                    && block
                        .anchor
                        .as_deref()
                        .is_some_and(|anchor| anchor.eq_ignore_ascii_case(&journal.anchor))
            })
        })
}

fn drive_journal(
    vault: &Vault,
    journal_dir: &Path,
    catalog: &Catalog,
    journal: &mut MoveJournal,
    save_lock: Option<&Mutex<()>>,
) -> Result<BlockMoveReport> {
    // Use the caller's snapshot for the two report revisions. Reopening Vault here would
    // walk every note while a commit caller holds the save lock.
    let root = vault.root();
    validate_journal_paths(root, journal)?;
    let mut written_hashes = std::collections::BTreeMap::new();
    let destination_hash = if journal.destination_create_only {
        match create_only_hash(root, &journal.destination, journal.destination_after.len()) {
            Ok(hash) => hash,
            Err(error) if journal.destination_written => {
                journal.source_refs_skipped = Some(format!(
                    "destination changed after extraction commit: {error}"
                ));
                save_journal(journal_dir, journal)?;
                return Err(error);
            }
            Err(error) => {
                let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
                return Err(error);
            }
        }
    } else {
        disk_hash(root, &journal.destination)
    };
    if journal.destination_create_only
        && journal.destination_written
        && destination_hash.as_deref() != Some(journal.destination_after_hash.as_str())
    {
        let error = Error::StalePlan(
            "destination changed after extraction commit; the external edit was preserved".into(),
        );
        journal.source_refs_skipped = Some(error.to_string());
        save_journal(journal_dir, journal)?;
        return Err(error);
    }
    if !journal.destination_written {
        if journal.destination_create_only {
            if destination_hash.as_deref() == Some(journal.destination_after_hash.as_str()) {
                journal.destination_written = true;
                save_journal(journal_dir, journal)?;
            } else if destination_hash.is_none() {
                match create_note_if_absent(root, &journal.destination, &journal.destination_after)
                {
                    Ok(true) => {
                        journal.destination_written = true;
                        written_hashes.insert(
                            journal.destination.clone(),
                            journal.destination_after_hash.clone(),
                        );
                        save_journal(journal_dir, journal)?;
                    }
                    Ok(false) | Err(Error::AlreadyExists(_)) => {
                        if create_only_hash(
                            root,
                            &journal.destination,
                            journal.destination_after.len(),
                        )?
                        .as_deref()
                            == Some(journal.destination_after_hash.as_str())
                        {
                            journal.destination_written = true;
                            save_journal(journal_dir, journal)?;
                        } else {
                            let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
                            return Err(Error::StalePlan(
                                "destination appeared after extraction was planned; no file was overwritten".into(),
                            ));
                        }
                    }
                    Err(error) => {
                        if create_only_hash(
                            root,
                            &journal.destination,
                            journal.destination_after.len(),
                        )
                        .ok()
                        .flatten()
                        .is_none()
                        {
                            let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
                        }
                        return Err(error);
                    }
                }
            } else {
                let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
                return Err(Error::StalePlan(
                    "destination appeared after extraction was planned; no file was overwritten"
                        .into(),
                ));
            }
        } else if destination_hash.as_deref() == Some(journal.destination_after_hash.as_str()) {
            journal.destination_written = true;
            save_journal(journal_dir, journal)?;
        } else if destination_hash.as_deref() == Some(journal.destination_before_hash.as_str()) {
            match write_revision_with_lock(
                root,
                &journal.destination,
                &journal.destination_after,
                &journal.destination_before_hash,
                save_lock,
            ) {
                Ok(true) => {
                    journal.destination_written = true;
                    written_hashes.insert(
                        journal.destination.clone(),
                        journal.destination_after_hash.clone(),
                    );
                    save_journal(journal_dir, journal)?;
                }
                Ok(false) => {
                    if destination_has_anchor(root, journal) {
                        journal.destination_written = true;
                        save_journal(journal_dir, journal)?;
                    } else {
                        let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
                        return Err(Error::StalePlan(
                            "destination revision changed before the commit point; plan again"
                                .into(),
                        ));
                    }
                }
                Err(error) => return Err(error),
            }
        } else if destination_hash.as_deref() != Some(journal.destination_before_hash.as_str())
            && destination_has_anchor(root, journal)
        {
            journal.destination_written = true;
            save_journal(journal_dir, journal)?;
        } else {
            let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
            return Err(Error::StalePlan(
                "destination revision changed before the commit point; plan again".into(),
            ));
        }
    }

    if !journal.source_refs_written {
        let current = disk_hash(root, &journal.source);
        if current.as_deref() == Some(journal.source_after_refs_hash.as_str()) {
            journal.source_refs_written = true;
            journal.source_refs_skipped = None;
            save_journal(journal_dir, journal)?;
        } else if current.as_deref() == Some(journal.source_before_hash.as_str()) {
            if journal.source_after_refs_hash == journal.source_before_hash {
                journal.source_refs_written = true;
                journal.source_refs_skipped = None;
            } else {
                match write_revision_with_lock(
                    root,
                    &journal.source,
                    &journal.source_after_refs,
                    &journal.source_before_hash,
                    save_lock,
                ) {
                    Ok(true) => {
                        journal.source_refs_written = true;
                        journal.source_refs_skipped = None;
                        written_hashes.insert(
                            journal.source.clone(),
                            journal.source_after_refs_hash.clone(),
                        );
                    }
                    Ok(false) => match disk_hash(root, &journal.source).as_deref() {
                        Some(hash) if hash == journal.source_after_refs_hash => {
                            journal.source_refs_written = true;
                            journal.source_refs_skipped = None;
                        }
                        Some(hash) if hash == journal.source_after_remove_hash => {
                            journal.source_refs_written = true;
                            journal.source_removed = true;
                            journal.source_refs_skipped = None;
                        }
                        _ => {
                            journal.source_refs_skipped =
                                Some("source changed after the destination commit".into());
                        }
                    },
                    Err(error) => journal.source_refs_skipped = Some(error.to_string()),
                }
            }
            save_journal(journal_dir, journal)?;
        } else {
            journal.source_refs_skipped =
                Some("source changed after the destination commit".into());
            save_journal(journal_dir, journal)?;
        }
    }

    for index in 0..journal.referrers.len() {
        // No planned hash means the referrer could not be read; leave it alone.
        if journal.referrers[index].done || journal.referrers[index].before_hash.is_empty() {
            continue;
        }
        let note = journal.referrers[index].note.clone();
        let before_hash = journal.referrers[index].before_hash.clone();
        let after_hash = journal.referrers[index].after_hash.clone();
        let current = disk_hash(root, &note);
        if current.as_deref() == Some(after_hash.as_str()) {
            journal.referrers[index].done = true;
            journal.referrers[index].skipped = None;
        } else if current.as_deref() == Some(before_hash.as_str()) {
            match write_revision_with_lock(
                root,
                &note,
                &journal.referrers[index].after,
                &before_hash,
                save_lock,
            ) {
                Ok(true) => {
                    journal.referrers[index].done = true;
                    journal.referrers[index].skipped = None;
                    written_hashes.insert(note.clone(), after_hash.clone());
                }
                Ok(false) => {
                    if disk_hash(root, &note).as_deref() == Some(after_hash.as_str()) {
                        journal.referrers[index].done = true;
                        journal.referrers[index].skipped = None;
                    } else {
                        journal.referrers[index].skipped =
                            Some("referrer changed during the move".into());
                    }
                }
                Err(error) => journal.referrers[index].skipped = Some(error.to_string()),
            }
        } else {
            journal.referrers[index].skipped =
                Some("referrer changed after the move was planned".into());
        }
        save_journal(journal_dir, journal)?;
    }

    if !journal.source_removed {
        let destination_contains_anchor = destination_has_anchor(root, journal);
        if !destination_contains_anchor {
            journal.source_refs_skipped =
                Some("destination no longer contains the moved block anchor".into());
            save_journal(journal_dir, journal)?;
        } else {
            let current = disk_hash(root, &journal.source);
            if current.as_deref() == Some(journal.source_after_remove_hash.as_str()) {
                journal.source_removed = true;
                journal.source_refs_skipped = None;
                save_journal(journal_dir, journal)?;
            } else if current.as_deref() == Some(journal.source_after_refs_hash.as_str()) {
                match write_revision_with_lock(
                    root,
                    &journal.source,
                    &journal.source_after_remove,
                    &journal.source_after_refs_hash,
                    save_lock,
                ) {
                    Ok(true) => {
                        journal.source_removed = true;
                        journal.source_refs_skipped = None;
                        written_hashes.insert(
                            journal.source.clone(),
                            journal.source_after_remove_hash.clone(),
                        );
                    }
                    Ok(false) => {
                        if disk_hash(root, &journal.source).as_deref()
                            == Some(journal.source_after_remove_hash.as_str())
                        {
                            journal.source_removed = true;
                            journal.source_refs_skipped = None;
                        } else {
                            journal.source_refs_skipped =
                                Some("source changed before block removal".into());
                        }
                    }
                    Err(error) => journal.source_refs_skipped = Some(error.to_string()),
                }
                save_journal(journal_dir, journal)?;
            } else {
                journal.source_refs_skipped = Some("source changed before block removal".into());
                save_journal(journal_dir, journal)?;
            }
        }
    }

    if journal.source_removed && !journal.identity_transitioned {
        match record_identity_transition(root, catalog, journal) {
            Ok(()) => {
                journal.identity_transitioned = true;
                journal.identity_error = None;
            }
            Err(error) => {
                if journal.identity_attempts > 0 {
                    journal.identity_error = Some(error.to_string());
                }
                journal.identity_attempts = journal.identity_attempts.saturating_add(1);
            }
        }
        save_journal(journal_dir, journal)?;
    }

    let mut report = report_for(vault, journal);
    report.written_hashes = written_hashes;
    if report.state == BlockMoveState::Completed
        && !report.catalog_pending
        && !report.sweep_pending
        && report.skipped_referrers.is_empty()
    {
        let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
    }
    Ok(report)
}

/// Commits a previously reviewed plan. All named revisions are checked before the
/// destination write; races after that commit point are skipped and reported.
pub fn commit_block_move(
    vault: &Vault,
    catalog: &Catalog,
    journal_dir: &Path,
    plan: BlockMovePlan,
) -> Result<BlockMoveReport> {
    validate_journal_dir(vault.root(), journal_dir)?;
    for (path, expected) in std::iter::once((
        plan.summary.source.note.as_str(),
        &plan.summary.source_revision,
    ))
    .chain(std::iter::once((
        plan.summary.destination.note.as_str(),
        &plan.summary.destination_revision,
    )))
    .chain(
        plan.summary
            .referrers
            .iter()
            .filter(|referrer| {
                referrer.note != plan.summary.source.note
                    && referrer.note != plan.summary.destination.note
            })
            .map(|referrer| (referrer.note.as_str(), &referrer.revision)),
    ) {
        let current = vault.read_note(path)?;
        if current.revision.hash != expected.hash {
            return Err(Error::StalePlan(format!(
                "'{path}' changed after the move was planned; review a new plan"
            )));
        }
    }
    let mut journal = plan.journal;
    validate_journal_paths(vault.root(), &journal)?;
    save_journal(journal_dir, &journal)?;
    drive_journal(vault, journal_dir, catalog, &mut journal, None)
}

/// Lists moves left in the local journal after a crash or a stale referrer.
pub fn incomplete_block_moves(journal_dir: &Path) -> Result<Vec<IncompleteBlockMove>> {
    read_journals(journal_dir)?
        .into_iter()
        .map(|(_, journal)| {
            let mut pending_notes = journal
                .referrers
                .iter()
                .filter(|edit| !edit.done)
                .map(|edit| edit.note.clone())
                .collect::<Vec<_>>();
            if !journal.source_removed {
                pending_notes.push(journal.source.clone());
            }
            if !journal.identity_transitioned {
                pending_notes.push(journal.destination.clone());
            }
            pending_notes.sort();
            pending_notes.dedup();
            let reason = journal
                .source_refs_skipped
                .clone()
                .or_else(|| {
                    journal
                        .referrers
                        .iter()
                        .find_map(|edit| edit.skipped.clone())
                })
                .or_else(|| {
                    journal
                        .sweep_referrers
                        .iter()
                        .find_map(|edit| edit.skipped.clone())
                })
                .or_else(|| journal.identity_error.clone())
                .or_else(|| journal.sweep_error.clone())
                .or_else(|| {
                    (!journal.identity_transitioned)
                        .then(|| "catalog identity transition is pending".into())
                })
                .or_else(|| {
                    journal
                        .sweep_pending
                        .then(|| "background referrer sweep is pending".into())
                })
                .unwrap_or_else(|| "move needs recovery".into());
            Ok(IncompleteBlockMove {
                move_id: journal.move_id,
                source: journal.source,
                destination: journal.destination,
                anchor: journal.anchor,
                reason,
                pending_notes,
            })
        })
        .collect()
}

fn refresh_referrers(vault: &Vault, reader: &IndexReader, journal: &mut MoveJournal) -> Result<()> {
    let anchors = journal.moved_anchors();
    let mut paths = indexed_journal_referrers(reader, vault, journal, &anchors)?;
    paths.extend(
        journal
            .referrers
            .iter()
            .filter(|edit| !edit.done)
            .map(|edit| edit.note.clone()),
    );

    let old = std::mem::take(&mut journal.referrers);
    let mut refreshed = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for note in paths {
        if note == journal.source {
            continue;
        }
        let prior = old.iter().find(|edit| edit.note == note);
        let read = match vault.read_note(&note) {
            Ok(file) => match file.text() {
                Some(_) => Ok(file),
                None => Err(Error::InvalidEncoding(note.clone())),
            },
            Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => continue,
            Err(Error::NotInVault(_)) => continue,
            Err(error) => Err(error),
        };
        let file = match read {
            Ok(file) => file,
            Err(error) => {
                // Evicted or not UTF-8: list it as pending and carry on with the others.
                seen.insert(note.clone());
                refreshed.push(NoteRewrite {
                    note,
                    before_hash: String::new(),
                    after_hash: String::new(),
                    after: String::new(),
                    done: false,
                    skipped: Some(error.to_string()),
                });
                continue;
            }
        };
        let text = file.text().unwrap_or_default();
        let patches = matching_journal_link_patches(vault, &note, text, journal, None);
        seen.insert(note.clone());
        if patches.is_empty() {
            if let Some(prior) = prior.filter(|edit| edit.done) {
                refreshed.push(prior.clone());
            }
            continue;
        }
        let after = apply_patches(text, &patches)?;
        refreshed.push(NoteRewrite {
            note,
            before_hash: file.revision.hash,
            after_hash: hash(&after),
            after,
            done: false,
            skipped: None,
        });
    }
    refreshed.extend(
        old.into_iter()
            .filter(|edit| edit.done && !seen.contains(&edit.note)),
    );
    refreshed.sort_by(|left, right| left.note.cmp(&right.note));
    journal.referrers = refreshed;
    Ok(())
}

fn indexed_journal_referrers(
    reader: &IndexReader,
    vault: &Vault,
    journal: &MoveJournal,
    anchors: &[String],
) -> Result<std::collections::BTreeSet<String>> {
    let mut paths = indexed_referrers(reader, vault, &journal.source, anchors)?
        .into_keys()
        .collect::<std::collections::BTreeSet<_>>();
    if journal.destination_create_only && !journal.extracted_headings.is_empty() {
        paths.extend(
            reader
                .backlinks(vault, &journal.source)?
                .into_iter()
                .map(|backlink| backlink.source_path),
        );
    }
    Ok(paths)
}

fn matching_journal_link_patches(
    vault: &Vault,
    note: &str,
    text: &str,
    journal: &MoveJournal,
    excluded: Option<&Range<usize>>,
) -> Vec<LinkPatch> {
    if journal.destination_create_only {
        let context = ExtractedLinkContext {
            source_note: journal.source.clone(),
            destination: journal.destination.clone(),
            anchors: journal
                .source_anchor
                .iter()
                .chain(
                    journal
                        .children
                        .iter()
                        .filter_map(|child| child.anchor.as_ref()),
                )
                .cloned()
                .collect::<Vec<_>>(),
            headings: journal.extracted_headings.clone(),
        };
        matching_extracted_link_patches(vault, note, text, &context, excluded)
    } else {
        matching_link_patches(
            vault,
            note,
            text,
            &journal.source,
            &journal.destination,
            &journal.moved_anchors(),
            excluded,
        )
    }
}

/// Leaves the source block where it is: no planned write can match this hash.
fn keep_source_block(journal: &mut MoveJournal, reason: &str) {
    journal.source_after_refs_hash = "source-block-kept".into();
    journal.source_refs_written = false;
    journal.source_refs_skipped = Some(reason.into());
}

/// Whether every non-blank line of `current` is also a line of `kept`, so `current` holds
/// nothing the planned removal would not have left.
fn only_removals(kept: &str, current: &str) -> bool {
    let mut unused = std::collections::HashMap::<&str, usize>::new();
    for line in kept.split(['\r', '\n']) {
        *unused.entry(line).or_default() += 1;
    }
    current
        .split(['\r', '\n'])
        .filter(|line| !line.trim().is_empty())
        .all(|line| match unused.get_mut(line) {
            Some(count) if *count > 0 => {
                *count -= 1;
                true
            }
            _ => false,
        })
}

fn refresh_source_steps(vault: &Vault, journal: &mut MoveJournal) -> Result<()> {
    let file = match vault.read_note(&journal.source) {
        Ok(file) => file,
        Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            journal.source_removed = true;
            return Ok(());
        }
        Err(Error::NotInVault(_)) => {
            journal.source_removed = true;
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(journal.source.clone()))?;
    if journal.destination_create_only {
        if file.revision.hash == journal.source_after_remove_hash {
            journal.source_refs_written = true;
            journal.source_refs_skipped = None;
            journal.source_removed = true;
        } else if file.revision.hash != journal.source_before_hash
            && file.revision.hash != journal.source_after_refs_hash
        {
            keep_source_block(
                journal,
                "the source note changed after the extraction commit",
            );
        }
        return Ok(());
    }
    let analysis = analyze(source);
    let fingerprints = crate::metadata::block_fingerprints(&journal.source, source, &analysis);
    let candidates = analysis
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(ordinal, block)| {
            let is_same = if let Some(anchor) = journal.source_anchor.as_deref() {
                block.anchor_status == Some(crate::markdown::AnchorStatus::Primary)
                    && block
                        .anchor
                        .as_deref()
                        .is_some_and(|found| found.eq_ignore_ascii_case(anchor))
            } else {
                fingerprints.get(ordinal) == Some(&journal.source_fingerprint)
            };
            is_same.then_some(ordinal)
        })
        .collect::<Vec<_>>();
    match candidates.as_slice() {
        [] => {
            // Gone only if nothing here is new: an edited block that no longer matches
            // must not pass for a removed one.
            let patches = matching_link_patches(
                vault,
                &journal.source,
                source,
                &journal.source,
                &journal.destination,
                &journal.moved_anchors(),
                None,
            );
            if only_removals(
                &journal.source_after_remove,
                &apply_patches(source, &patches)?,
            ) {
                journal.source_removed = true;
            } else {
                keep_source_block(journal, "the source block changed after the move commit");
            }
            return Ok(());
        }
        [ordinal] => {
            let block = &analysis.blocks[*ordinal];
            let span = block_span(source, block, true)?;
            let unchanged = if journal.source_block_hash.is_empty() {
                fingerprints[*ordinal].content_hash == journal.source_fingerprint.content_hash
            } else {
                hash(source[span.clone()].trim_end()) == journal.source_block_hash
            };
            if !unchanged {
                // Removing it now would delete the edit: the destination has the old text.
                keep_source_block(journal, "the source block changed after the move commit");
                return Ok(());
            }
            let patches = matching_link_patches(
                vault,
                &journal.source,
                source,
                &journal.source,
                &journal.destination,
                &journal.moved_anchors(),
                Some(&span),
            );
            let after_refs = apply_patches(source, &patches)?;
            let removal = removal_range(source, &span);
            let start = shift_before(removal.start, &patches);
            let end = shift_before(removal.end, &patches);
            let offsets = SourceOffsetMap::new(after_refs.as_bytes())
                .map_err(|error| Error::UnsafePatch(error.to_string()))?;
            let after_remove = offsets
                .apply_source_edit(start..end, "")
                .map_err(|error| Error::UnsafePatch(error.to_string()))?;
            journal.source_fingerprint = fingerprints[*ordinal].clone();
            // The block's text is unchanged, so its nested blocks are in the same order.
            for (child, nested) in journal
                .children
                .iter_mut()
                .zip(descendants(&analysis, *ordinal))
            {
                child.fingerprint = fingerprints[nested].clone();
            }
            journal.source_before_hash = file.revision.hash;
            journal.source_after_refs_hash = hash(&after_refs);
            journal.source_after_refs = after_refs;
            journal.source_after_remove_hash = hash(&after_remove);
            journal.source_after_remove = after_remove;
            journal.source_refs_written = false;
            journal.source_refs_skipped = None;
            journal.source_removed = false;
        }
        _ => {
            keep_source_block(
                journal,
                "the source block is ambiguous after the move commit; it was left in place",
            );
        }
    }
    Ok(())
}

fn resume_journal(
    vault: &Vault,
    journal_dir: &Path,
    catalog: &Catalog,
    reader: &IndexReader,
    journal: &mut MoveJournal,
    save_lock: Option<&Mutex<()>>,
) -> Result<BlockMoveReport> {
    validate_journal_paths(vault.root(), journal)?;
    if journal.destination_written {
        refresh_referrers(vault, reader, journal)?;
        if !journal.source_removed {
            refresh_source_steps(vault, journal)?;
        }
        if journal.source_removed
            && journal.referrers.iter().all(|edit| edit.done)
            && !journal.moved_anchors().is_empty()
        {
            journal.sweep_pending = true;
        }
        save_journal(journal_dir, journal)?;
    }
    drive_journal(vault, journal_dir, catalog, journal, save_lock)
}

/// Rewrites indexed leftovers after the main move has committed. It never takes the
/// session save lock during the index lookup or scan; each note is written only if the
/// revision just read still matches.
pub fn sweep_block_move(
    vault: &Vault,
    reader: &IndexReader,
    journal_dir: &Path,
    move_id: &str,
) -> Result<BlockMoveReport> {
    sweep_block_move_inner(vault, reader, journal_dir, move_id, None)
}

pub(crate) fn sweep_block_move_with_save_lock(
    vault: &Vault,
    reader: &IndexReader,
    journal_dir: &Path,
    move_id: &str,
    save_lock: &Mutex<()>,
) -> Result<BlockMoveReport> {
    sweep_block_move_inner(vault, reader, journal_dir, move_id, Some(save_lock))
}

fn sweep_block_move_inner(
    vault: &Vault,
    reader: &IndexReader,
    journal_dir: &Path,
    move_id: &str,
    save_lock: Option<&Mutex<()>>,
) -> Result<BlockMoveReport> {
    validate_journal_dir(vault.root(), journal_dir)?;
    if Uuid::parse_str(move_id).is_err() {
        return Err(Error::Catalog("block move ID is invalid".into()));
    }
    let path = journal_path(journal_dir, move_id);
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    let mut journal: MoveJournal = serde_json::from_slice(&bytes).map_err(|error| Error::Io {
        path: path.clone(),
        source: io::Error::other(error),
    })?;
    if journal.version != JOURNAL_VERSION || journal.move_id != move_id {
        return Err(Error::Catalog(
            "block move journal version or ID is invalid".into(),
        ));
    }
    if !journal.sweep_pending
        || !journal.source_removed
        || journal.referrers.iter().any(|edit| !edit.done)
    {
        return Ok(report_for(vault, &journal));
    }
    let anchors = journal.moved_anchors();
    if anchors.is_empty()
        && (!journal.destination_create_only || journal.extracted_headings.is_empty())
    {
        journal.sweep_pending = false;
        save_journal(journal_dir, &journal)?;
        return Ok(report_for(vault, &journal));
    }

    let mut notes = match indexed_journal_referrers(reader, vault, &journal, &anchors) {
        Ok(referrers) => {
            journal.sweep_error = None;
            referrers
        }
        Err(error) => {
            journal.sweep_error = Some(error.to_string());
            journal.sweep_pending = true;
            save_journal(journal_dir, &journal)?;
            return Ok(report_for(vault, &journal));
        }
    };
    notes.extend(
        journal
            .sweep_referrers
            .iter()
            .filter(|edit| !edit.done)
            .map(|edit| edit.note.clone()),
    );

    let old = std::mem::take(&mut journal.sweep_referrers);
    let mut updated = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut wrote_any = false;
    let mut sweep_written_hashes = std::collections::BTreeMap::new();
    for note in notes {
        let prior = old.iter().find(|edit| edit.note == note);
        let file = match vault.read_note(&note) {
            Ok(file) => file,
            Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                seen.insert(note.clone());
                continue;
            }
            Err(Error::NotInVault(_)) => {
                seen.insert(note.clone());
                continue;
            }
            Err(error) => {
                seen.insert(note.clone());
                updated.push(NoteRewrite {
                    note,
                    before_hash: String::new(),
                    after_hash: String::new(),
                    after: String::new(),
                    done: false,
                    skipped: Some(format!("could not read referrer during sweep: {error}")),
                });
                continue;
            }
        };
        let Some(text) = file.text() else {
            seen.insert(note.clone());
            updated.push(NoteRewrite {
                note,
                before_hash: file.revision.hash.clone(),
                after_hash: file.revision.hash,
                after: String::new(),
                done: false,
                skipped: Some("referrer is not valid UTF-8".into()),
            });
            continue;
        };
        let patches = matching_journal_link_patches(vault, &note, text, &journal, None);
        seen.insert(note.clone());
        if patches.is_empty() {
            if let Some(prior) = prior.filter(|edit| edit.done) {
                updated.push(prior.clone());
            }
            continue;
        }
        let after = match apply_patches(text, &patches) {
            Ok(after) => after,
            Err(error) => {
                updated.push(NoteRewrite {
                    note,
                    before_hash: file.revision.hash.clone(),
                    after_hash: file.revision.hash.clone(),
                    after: text.to_string(),
                    done: false,
                    skipped: Some(error.to_string()),
                });
                continue;
            }
        };
        let after_hash = hash(&after);
        match write_revision_with_lock(vault.root(), &note, &after, &file.revision.hash, save_lock)
        {
            Ok(true) => {
                wrote_any = true;
                sweep_written_hashes.insert(note.clone(), after_hash.clone());
                updated.push(NoteRewrite {
                    note,
                    before_hash: file.revision.hash,
                    after_hash,
                    after,
                    done: true,
                    skipped: None,
                });
            }
            Ok(false) => updated.push(NoteRewrite {
                note,
                before_hash: file.revision.hash.clone(),
                after_hash,
                after,
                done: false,
                skipped: Some("referrer changed during the background sweep".into()),
            }),
            Err(error) => updated.push(NoteRewrite {
                note,
                before_hash: file.revision.hash.clone(),
                after_hash,
                after,
                done: false,
                skipped: Some(error.to_string()),
            }),
        }
    }
    updated.extend(
        old.into_iter()
            .filter(|edit| edit.done && !seen.contains(&edit.note)),
    );
    updated.sort_by(|left, right| left.note.cmp(&right.note));
    journal.sweep_referrers = updated;
    // A successful write must be indexed before the next pass decides the sweep is clear.
    journal.sweep_pending = wrote_any;
    save_journal(journal_dir, &journal)?;
    let mut report = report_for(vault, &journal);
    report.sweep_written_hashes = sweep_written_hashes;
    if report.state == BlockMoveState::Completed
        && !report.catalog_pending
        && !report.sweep_pending
        && report.skipped_referrers.is_empty()
    {
        let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
    }
    Ok(report)
}

/// Resumes one journal by rechecking current source and referrer contents. This may add
/// indexed referrers and never overwrites a note without its latest revision hash.
pub fn resume_block_move(
    vault: &Vault,
    reader: &IndexReader,
    catalog: &Catalog,
    journal_dir: &Path,
    move_id: &str,
) -> Result<BlockMoveReport> {
    resume_block_move_inner(vault, reader, catalog, journal_dir, move_id, None)
}

pub(crate) fn resume_block_move_with_save_lock(
    vault: &Vault,
    reader: &IndexReader,
    catalog: &Catalog,
    journal_dir: &Path,
    move_id: &str,
    save_lock: &Mutex<()>,
) -> Result<BlockMoveReport> {
    resume_block_move_inner(
        vault,
        reader,
        catalog,
        journal_dir,
        move_id,
        Some(save_lock),
    )
}

fn resume_block_move_inner(
    vault: &Vault,
    reader: &IndexReader,
    catalog: &Catalog,
    journal_dir: &Path,
    move_id: &str,
    save_lock: Option<&Mutex<()>>,
) -> Result<BlockMoveReport> {
    let mut journal = load_journal(vault.root(), journal_dir, move_id)?;
    resume_journal(vault, journal_dir, catalog, reader, &mut journal, save_lock)
}

fn load_journal(root: &Path, journal_dir: &Path, move_id: &str) -> Result<MoveJournal> {
    validate_journal_dir(root, journal_dir)?;
    if Uuid::parse_str(move_id).is_err() {
        return Err(Error::Catalog("block move ID is invalid".into()));
    }
    let path = journal_path(journal_dir, move_id);
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    let journal: MoveJournal = serde_json::from_slice(&bytes).map_err(|error| Error::Io {
        path: path.clone(),
        source: io::Error::other(error),
    })?;
    if journal.version != JOURNAL_VERSION || journal.move_id != move_id {
        return Err(Error::Catalog(
            "block move journal version or ID is invalid".into(),
        ));
    }
    Ok(journal)
}

/// The notes Finish would still write that are no longer at a revision the journal recorded.
fn changed_since_journal(root: &Path, journal: &MoveJournal) -> Vec<BlockMoveChangedNote> {
    let mut steps: Vec<(&str, Vec<&str>)> = Vec::new();
    if !journal.destination_written {
        let hashes = [
            &journal.destination_before_hash,
            &journal.destination_after_hash,
        ];
        steps.push((&journal.destination, hashes.map(String::as_str).to_vec()));
    }
    if !journal.source_removed {
        let hashes = [
            &journal.source_before_hash,
            &journal.source_after_refs_hash,
            &journal.source_after_remove_hash,
        ];
        steps.push((&journal.source, hashes.map(String::as_str).to_vec()));
    }
    for edit in journal.referrers.iter().filter(|edit| !edit.done) {
        steps.push((&edit.note, vec![&edit.before_hash, &edit.after_hash]));
    }
    let mut changed = std::collections::BTreeMap::new();
    for (note, expected) in steps {
        // A note that cannot be read has no hash, so it always needs confirmation.
        let hash = disk_hash(root, note).unwrap_or_default();
        if hash.is_empty() || !expected.contains(&hash.as_str()) {
            changed.insert(note.to_string(), hash);
        }
    }
    changed
        .into_iter()
        .map(|(note, hash)| BlockMoveChangedNote { note, hash })
        .collect()
}

/// Finishes an incomplete move (D131). Nothing is written while a note it would change is at
/// a revision neither the journal nor `confirmed` (note to hash) names.
pub(crate) fn finish_block_move_with_save_lock(
    vault: &Vault,
    reader: &IndexReader,
    catalog: &Catalog,
    journal_dir: &Path,
    move_id: &str,
    confirmed: &std::collections::BTreeMap<String, String>,
    save_lock: Option<&Mutex<()>>,
) -> Result<BlockMoveFinish> {
    let mut journal = load_journal(vault.root(), journal_dir, move_id)?;
    validate_journal_paths(vault.root(), &journal)?;
    let changed = changed_since_journal(vault.root(), &journal);
    if changed
        .iter()
        .any(|note| confirmed.get(&note.note) != Some(&note.hash))
    {
        return Ok(BlockMoveFinish::Changed { notes: changed });
    }
    let report = resume_journal(vault, journal_dir, catalog, reader, &mut journal, save_lock)?;
    Ok(BlockMoveFinish::Finished { report })
}

/// Drops an incomplete move (D131) without writing any note. Past the commit point both
/// copies stay, and the destination keeps the block's catalog ID.
pub fn dismiss_block_move(
    vault: &Vault,
    catalog: &Catalog,
    journal_dir: &Path,
    move_id: &str,
) -> Result<()> {
    let journal = load_journal(vault.root(), journal_dir, move_id)?;
    validate_journal_paths(vault.root(), &journal)?;
    // The anchor is new to both notes, so finding it there means the destination was written.
    if !journal.identity_transitioned && destination_has_anchor(vault.root(), &journal) {
        record_identity_transition(vault.root(), catalog, &journal)?;
    }
    let path = journal_path(journal_dir, move_id);
    fs::remove_file(&path).map_err(|error| io_error(&path, error))
}

/// Replays every known block-move journal during session startup. Incomplete moves remain
/// durable and visible to `incomplete_block_moves` for a later retry.
pub fn recover_block_moves(
    vault: &Vault,
    catalog: &Catalog,
    reader: &IndexReader,
    journal_dir: &Path,
) -> Result<Vec<BlockMoveReport>> {
    validate_journal_dir(vault.root(), journal_dir)?;
    let mut reports = Vec::new();
    for (_, mut journal) in read_journals(journal_dir)? {
        match resume_journal(vault, journal_dir, catalog, reader, &mut journal, None) {
            Ok(report) => reports.push(report),
            Err(Error::StalePlan(_)) if !journal.destination_written => {
                // The journal was written, but the commit point was never reached. Drop
                // the stale plan and let the UI create a fresh one.
            }
            Err(error) => {
                // One unreadable note must not stop the vault from opening. The journal
                // on disk stays for a later retry.
                journal.source_refs_skipped = Some(error.to_string());
                let mut report = report_for(vault, &journal);
                report.state = BlockMoveState::Incomplete;
                reports.push(report);
            }
        }
    }
    Ok(reports)
}

fn unique_move_anchor(
    fingerprint: &BlockFingerprint,
    source: &Analysis,
    source_ordinal: usize,
    destination: &Analysis,
) -> Result<String> {
    let limit = source
        .blocks
        .len()
        .saturating_add(destination.blocks.len())
        .min(u32::MAX as usize) as u32;
    for collision in 0..=limit {
        let candidate = crate::metadata::portable_anchor(fingerprint, collision)?;
        let source_used = source.blocks.iter().enumerate().any(|(ordinal, block)| {
            ordinal != source_ordinal
                && block
                    .anchor
                    .as_deref()
                    .is_some_and(|anchor| anchor.eq_ignore_ascii_case(&candidate))
        });
        let destination_used = destination.blocks.iter().any(|block| {
            block
                .anchor
                .as_deref()
                .is_some_and(|anchor| anchor.eq_ignore_ascii_case(&candidate))
        });
        if !source_used && !destination_used {
            return Ok(candidate);
        }
    }
    Err(Error::UnsafePatch(
        "could not find a unique portable anchor for the move".into(),
    ))
}

fn validated_note_path(root: &Path, note: &str) -> Result<(PathBuf, bool)> {
    let relative = Path::new(note);
    let portable_path = note.split('/').all(|component| {
        !component.is_empty()
            && component != "."
            && component != ".."
            && !component.ends_with(['.', ' '])
            && !component
                .chars()
                .any(|character| character.is_control() || "<>:\"|?*\\".contains(character))
            && !matches!(
                component
                    .split('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_uppercase()
                    .as_str(),
                "CON"
                    | "PRN"
                    | "AUX"
                    | "NUL"
                    | "COM1"
                    | "COM2"
                    | "COM3"
                    | "COM4"
                    | "COM5"
                    | "COM6"
                    | "COM7"
                    | "COM8"
                    | "COM9"
                    | "LPT1"
                    | "LPT2"
                    | "LPT3"
                    | "LPT4"
                    | "LPT5"
                    | "LPT6"
                    | "LPT7"
                    | "LPT8"
                    | "LPT9"
                    | "CONIN$"
                    | "CONOUT$"
            )
    });
    if !is_note(relative)
        || !portable_path
        || !relative
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
    {
        return Err(Error::InvalidPath(note.to_string()));
    }
    let root = root.canonicalize().map_err(|error| io_error(root, error))?;
    let mut parent = root.clone();
    let mut missing_parent = false;
    for component in relative.parent().into_iter().flat_map(Path::components) {
        let std::path::Component::Normal(name) = component else {
            return Err(Error::InvalidPath(note.to_string()));
        };
        parent.push(name);
        if missing_parent {
            continue;
        }
        match fs::symlink_metadata(&parent) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(Error::InvalidPath(note.to_string()));
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(Error::NotAFolder(parent));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing_parent = true,
            Err(error) => return Err(io_error(&parent, error)),
        }
    }
    if !missing_parent {
        let canonical_parent = parent
            .canonicalize()
            .map_err(|error| io_error(&parent, error))?;
        if !canonical_parent.starts_with(&root) {
            return Err(Error::InvalidPath(note.to_string()));
        }
    }
    Ok((root.join(relative), missing_parent))
}

fn validate_new_note_path(root: &Path, note: &str) -> Result<()> {
    let (path, _) = validated_note_path(root, note)?;
    match fs::symlink_metadata(&path) {
        Ok(_) => Err(Error::AlreadyExists(note.to_string())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(&path, error)),
    }
}

fn create_parent_directories(root: &Path, note: &str) -> Result<Vec<PathBuf>> {
    validate_new_note_path(root, note)?;
    let root = root.canonicalize().map_err(|error| io_error(root, error))?;
    let mut parent = root.clone();
    let mut created = Vec::new();
    let result = (|| -> Result<()> {
        for component in Path::new(note)
            .parent()
            .into_iter()
            .flat_map(Path::components)
        {
            let std::path::Component::Normal(name) = component else {
                return Err(Error::InvalidPath(note.to_string()));
            };
            parent.push(name);
            match fs::symlink_metadata(&parent) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(Error::InvalidPath(note.to_string()));
                }
                Ok(metadata) if !metadata.is_dir() => {
                    return Err(Error::NotAFolder(parent.clone()));
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    match fs::create_dir(&parent) {
                        Ok(()) => created.push(parent.clone()),
                        Err(create_error)
                            if create_error.kind() == io::ErrorKind::AlreadyExists =>
                        {
                            let metadata = fs::symlink_metadata(&parent)
                                .map_err(|error| io_error(&parent, error))?;
                            if metadata.file_type().is_symlink() {
                                return Err(Error::InvalidPath(note.to_string()));
                            }
                            if !metadata.is_dir() {
                                return Err(Error::NotAFolder(parent.clone()));
                            }
                        }
                        Err(error) => return Err(io_error(&parent, error)),
                    }
                }
                Err(error) => return Err(io_error(&parent, error)),
            }
        }
        let canonical_parent = parent
            .canonicalize()
            .map_err(|error| io_error(&parent, error))?;
        if !canonical_parent.starts_with(&root) {
            return Err(Error::InvalidPath(note.to_string()));
        }
        Ok(())
    })();
    if let Err(error) = result {
        for path in created.iter().rev() {
            let _ = fs::remove_dir(path);
        }
        return Err(error);
    }
    Ok(created)
}

fn open_note_parent(root: &Path, note: &str) -> Result<File> {
    let (_, missing_parent) = validated_note_path(root, note)?;
    if missing_parent {
        return Err(Error::InvalidPath(note.to_string()));
    }
    let canonical_root = root.canonicalize().map_err(|error| io_error(root, error))?;
    let mut directory = open_note_root_directory(&canonical_root)
        .map_err(|error| note_parent_error(root, note, error))?;
    for component in Path::new(note)
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        let std::path::Component::Normal(name) = component else {
            return Err(Error::InvalidPath(note.to_string()));
        };
        directory = open_note_directory_at(&directory, name)
            .map_err(|error| note_parent_error(root, note, error))?;
    }
    Ok(directory)
}

fn note_parent_error(root: &Path, note: &str, error: io::Error) -> Error {
    #[cfg(unix)]
    if matches!(
        error.raw_os_error(),
        Some(libc::ELOOP) | Some(libc::ENOTDIR)
    ) {
        return Error::InvalidPath(note.to_string());
    }
    #[cfg(windows)]
    if error.kind() == io::ErrorKind::InvalidInput {
        return Error::InvalidPath(note.to_string());
    }
    io_error(&root.join(note), error)
}

#[cfg(unix)]
fn open_note_root_directory(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = OpenOptions::new();
    options
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW);
    options.open(path)
}

#[cfg(unix)]
fn open_note_directory_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_RDONLY,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    let directory = unsafe { File::from_raw_fd(fd) };
    if !directory.metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "note parent is not a directory",
        ));
    }
    Ok(directory)
}

#[cfg(windows)]
fn open_note_root_directory(path: &Path) -> io::Result<File> {
    note_directory_windows::open_root(path)
}

#[cfg(windows)]
fn open_note_directory_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    note_directory_windows::open_directory_at(parent, name)
}

#[cfg(unix)]
fn open_note_file_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_RDONLY,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(windows)]
fn open_note_file_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    note_directory_windows::open_file_for_read_at(parent, name)
}

#[cfg(unix)]
fn create_note_temporary(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_CLOEXEC | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_WRONLY,
            0o666,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(windows)]
fn create_note_temporary(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    note_directory_windows::create_temporary(parent, name)
}

fn link_note_if_absent(
    parent: &File,
    root: &Path,
    note: &str,
    temporary_name: &std::ffi::OsStr,
    temporary_file: &File,
) -> Result<bool> {
    let path = root.join(note);
    #[cfg(unix)]
    let _ = temporary_file;
    #[cfg(unix)]
    let result = link_note_at_unix(parent, note, temporary_name);
    #[cfg(windows)]
    let result = note_directory_windows::move_temporary_into_place(parent, note, temporary_file);
    match result {
        Ok(()) => {
            let current_parent = match open_note_parent(root, note) {
                Ok(parent) => parent,
                Err(error) => {
                    remove_note_destination(parent, note, temporary_file)
                        .map_err(|cleanup| io_error(&path, cleanup))?;
                    return Err(error);
                }
            };
            match note_parents_match(parent, &current_parent) {
                Ok(true) => Ok(true),
                Ok(false) => {
                    remove_note_destination(parent, note, temporary_file)
                        .map_err(|cleanup| io_error(&path, cleanup))?;
                    Err(Error::InvalidPath(note.to_string()))
                }
                Err(error) => {
                    remove_note_destination(parent, note, temporary_file)
                        .map_err(|cleanup| io_error(&path, cleanup))?;
                    Err(io_error(&path, error))
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(io_error(&path, error)),
    }
}

#[cfg(unix)]
fn link_note_at_unix(
    parent: &File,
    note: &str,
    temporary_name: &std::ffi::OsStr,
) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;

    let destination_name = Path::new(note)
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "note has no file name"))?;
    let temporary_name = CString::new(temporary_name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let destination_name = CString::new(destination_name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let result = unsafe {
        libc::linkat(
            parent.as_raw_fd(),
            temporary_name.as_ptr(),
            parent.as_raw_fd(),
            destination_name.as_ptr(),
            0,
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(unix)]
fn note_parents_match(left: &File, right: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;

    let left = left.metadata()?;
    let right = right.metadata()?;
    Ok(left.dev() == right.dev() && left.ino() == right.ino())
}

#[cfg(windows)]
fn note_parents_match(left: &File, right: &File) -> io::Result<bool> {
    note_directory_windows::same_directory(left, right)
}

#[cfg(unix)]
fn remove_note_destination(parent: &File, note: &str, _file: &File) -> io::Result<()> {
    let name = Path::new(note)
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "note has no file name"))?;
    unlink_note_name(parent, name)
}

#[cfg(windows)]
fn remove_note_destination(_parent: &File, _note: &str, file: &File) -> io::Result<()> {
    note_directory_windows::remove_temporary(file)
}

#[cfg(unix)]
fn remove_note_temporary(parent: &File, name: &std::ffi::OsStr, _file: &File) -> io::Result<()> {
    unlink_note_name(parent, name)
}

#[cfg(unix)]
fn unlink_note_name(parent: &File, name: &std::ffi::OsStr) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;

    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let result = unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), 0) };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn remove_note_temporary(_parent: &File, _name: &std::ffi::OsStr, file: &File) -> io::Result<()> {
    note_directory_windows::remove_temporary(file)
}

pub(crate) fn create_note_if_absent(root: &Path, note: &str, text: &str) -> Result<bool> {
    let mut created_dirs = create_parent_directories(root, note)?;
    let path = root.join(note);
    let parent_path = path
        .parent()
        .ok_or_else(|| Error::InvalidPath(note.to_string()))?;
    let temporary_name =
        std::ffi::OsString::from(format!(".notes-app-extract-{}.tmp", Uuid::new_v4()));
    let temporary_path = parent_path.join(&temporary_name);
    let parent = match open_note_parent(root, note) {
        Ok(parent) => parent,
        Err(error) => {
            for directory in created_dirs.drain(..).rev() {
                let _ = fs::remove_dir(directory);
            }
            return Err(error);
        }
    };
    let mut file = match create_note_temporary(&parent, &temporary_name) {
        Ok(file) => file,
        Err(error) => {
            for directory in created_dirs.drain(..).rev() {
                let _ = fs::remove_dir(directory);
            }
            return Err(io_error(&temporary_path, error));
        }
    };
    let result = (|| -> Result<bool> {
        file.write_all(text.as_bytes())
            .map_err(|error| io_error(&temporary_path, error))?;
        file.sync_all()
            .map_err(|error| io_error(&temporary_path, error))?;
        if link_note_if_absent(&parent, root, note, &temporary_name, &file)? {
            #[cfg(unix)]
            {
                remove_note_temporary(&parent, &temporary_name, &file)
                    .map_err(|error| io_error(&temporary_path, error))?;
                parent
                    .sync_all()
                    .map_err(|error| io_error(parent_path, error))?;
            }
            Ok(true)
        } else {
            Ok(false)
        }
    })();
    if !matches!(&result, Ok(true)) {
        let _ = remove_note_temporary(&parent, &temporary_name, &file);
    }
    if !matches!(&result, Ok(true)) && fs::symlink_metadata(&path).is_err() {
        for directory in created_dirs.drain(..).rev() {
            let _ = fs::remove_dir(directory);
        }
    }
    result
}

#[cfg(windows)]
mod note_directory_windows {
    use std::ffi::{OsStr, c_void};
    use std::fs::File;
    use std::io;
    use std::mem::{offset_of, size_of};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::path::Path;
    use std::ptr;

    type Handle = *mut c_void;

    const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_READ_DATA: u32 = 0x0000_0001;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const FILE_TRAVERSE: u32 = 0x0000_0020;
    const FILE_WRITE_DATA: u32 = 0x0000_0002;
    const DELETE: u32 = 0x0001_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x0000_0007;
    const OPEN_EXISTING: u32 = 3;
    const FILE_OPEN: u32 = 1;
    const FILE_CREATE: u32 = 2;
    const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;
    const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;
    const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
    const FILE_ID_INFO_CLASS: i32 = 18;
    const FILE_RENAME_INFO_CLASS: i32 = 3;
    const FILE_DISPOSITION_INFO_CLASS: i32 = 4;

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *mut u16,
    }

    #[repr(C)]
    struct ObjectAttributes {
        length: u32,
        root_directory: Handle,
        object_name: *mut UnicodeString,
        attributes: u32,
        security_descriptor: *mut c_void,
        security_quality_of_service: *mut c_void,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    union IoStatus {
        status: i32,
        pointer: *mut c_void,
    }

    #[repr(C)]
    struct IoStatusBlock {
        status: IoStatus,
        information: usize,
    }

    #[repr(C)]
    struct FileRenameInfo {
        replace_if_exists: u8,
        root_directory: Handle,
        file_name_length: u32,
        file_name: [u16; 1],
    }

    #[repr(C)]
    struct FileDispositionInfo {
        delete_file: u8,
    }

    #[repr(C)]
    struct FileIdInfo {
        volume_serial_number: u64,
        file_id: [u8; 16],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            file_name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security_attributes: *const c_void,
            creation_disposition: u32,
            flags_and_attributes: u32,
            template_file: Handle,
        ) -> Handle;
        fn GetFileInformationByHandleEx(
            file: Handle,
            information_class: i32,
            information: *mut c_void,
            size: u32,
        ) -> i32;
        fn SetFileInformationByHandle(
            file: Handle,
            information_class: i32,
            information: *const c_void,
            size: u32,
        ) -> i32;
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtCreateFile(
            file: *mut Handle,
            desired_access: u32,
            object_attributes: *const ObjectAttributes,
            io_status_block: *mut IoStatusBlock,
            allocation_size: *const i64,
            file_attributes: u32,
            share_access: u32,
            create_disposition: u32,
            create_options: u32,
            ea_buffer: *const c_void,
            ea_length: u32,
        ) -> i32;
        fn RtlNtStatusToDosError(status: i32) -> u32;
    }

    pub(super) fn open_root(path: &Path) -> io::Result<File> {
        let mut wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
        wide.push(0);
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_READ_ATTRIBUTES | FILE_TRAVERSE | SYNCHRONIZE,
                FILE_SHARE_READ_WRITE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                ptr::null_mut(),
            )
        };
        if handle == -1isize as Handle {
            return Err(io::Error::last_os_error());
        }
        let directory = unsafe { File::from_raw_handle(handle) };
        ensure_directory(&directory)?;
        Ok(directory)
    }

    pub(super) fn open_directory_at(parent: &File, name: &OsStr) -> io::Result<File> {
        let directory = open_relative(parent, name, true, false)?;
        ensure_directory(&directory)?;
        Ok(directory)
    }

    pub(super) fn create_temporary(parent: &File, name: &OsStr) -> io::Result<File> {
        open_relative(parent, name, false, false)
    }

    pub(super) fn open_file_for_read_at(parent: &File, name: &OsStr) -> io::Result<File> {
        open_relative(parent, name, false, true)
    }

    fn open_relative(
        parent: &File,
        name: &OsStr,
        directory: bool,
        read_only: bool,
    ) -> io::Result<File> {
        let mut wide = name.encode_wide().collect::<Vec<_>>();
        let name_bytes = wide
            .len()
            .checked_mul(size_of::<u16>())
            .filter(|length| *length <= u16::MAX as usize)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "path component too long")
            })?;
        if wide.is_empty() || wide.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path component is empty or contains a null",
            ));
        }
        let mut name = UnicodeString {
            length: name_bytes as u16,
            maximum_length: name_bytes as u16,
            buffer: wide.as_mut_ptr(),
        };
        let attributes = ObjectAttributes {
            length: size_of::<ObjectAttributes>() as u32,
            root_directory: parent.as_raw_handle() as Handle,
            object_name: &mut name,
            attributes: OBJ_CASE_INSENSITIVE,
            security_descriptor: ptr::null_mut(),
            security_quality_of_service: ptr::null_mut(),
        };
        let mut status_block = IoStatusBlock {
            status: IoStatus { status: 0 },
            information: 0,
        };
        let mut handle = ptr::null_mut();
        let (access, disposition, options, file_attributes) = if directory {
            (
                FILE_READ_ATTRIBUTES | FILE_TRAVERSE | SYNCHRONIZE,
                FILE_OPEN,
                FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                0,
            )
        } else if read_only {
            (
                FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                FILE_OPEN,
                FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                0,
            )
        } else {
            (
                FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE,
                FILE_CREATE,
                FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                FILE_ATTRIBUTE_NORMAL,
            )
        };
        let status = unsafe {
            NtCreateFile(
                &mut handle,
                access,
                &attributes,
                &mut status_block,
                ptr::null(),
                file_attributes,
                FILE_SHARE_READ_WRITE_DELETE,
                disposition,
                options,
                ptr::null(),
                0,
            )
        };
        if status < 0 {
            let error = unsafe { RtlNtStatusToDosError(status) };
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    fn ensure_directory(file: &File) -> io::Result<()> {
        let metadata = file.metadata()?;
        if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "note parent is not a normal directory",
            ));
        }
        Ok(())
    }

    pub(super) fn same_directory(left: &File, right: &File) -> io::Result<bool> {
        fn identity(file: &File) -> io::Result<(u64, [u8; 16])> {
            let mut info = FileIdInfo {
                volume_serial_number: 0,
                file_id: [0; 16],
            };
            let succeeded = unsafe {
                GetFileInformationByHandleEx(
                    file.as_raw_handle() as Handle,
                    FILE_ID_INFO_CLASS,
                    (&mut info as *mut FileIdInfo).cast(),
                    size_of::<FileIdInfo>() as u32,
                )
            };
            if succeeded == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok((info.volume_serial_number, info.file_id))
            }
        }

        Ok(identity(left)? == identity(right)?)
    }

    pub(super) fn move_temporary_into_place(
        parent: &File,
        note: &str,
        temporary_file: &File,
    ) -> io::Result<()> {
        let name = Path::new(note)
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "note has no file name"))?;
        let wide = name.encode_wide().collect::<Vec<_>>();
        let name_bytes = wide
            .len()
            .checked_mul(size_of::<u16>())
            .filter(|length| *length <= u32::MAX as usize)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "path component too long")
            })?;
        let name_offset = offset_of!(FileRenameInfo, file_name);
        let size = name_offset
            .checked_add(name_bytes)
            .filter(|size| *size <= u32::MAX as usize)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "path component too long")
            })?;
        let words = size.div_ceil(size_of::<usize>());
        let mut buffer = vec![0usize; words];
        let info = buffer.as_mut_ptr().cast::<FileRenameInfo>();
        unsafe {
            ptr::addr_of_mut!((*info).replace_if_exists).write(0);
            ptr::addr_of_mut!((*info).root_directory).write(parent.as_raw_handle() as Handle);
            ptr::addr_of_mut!((*info).file_name_length).write(name_bytes as u32);
            ptr::copy_nonoverlapping(
                wide.as_ptr(),
                buffer
                    .as_mut_ptr()
                    .cast::<u8>()
                    .add(name_offset)
                    .cast::<u16>(),
                wide.len(),
            );
        }
        let succeeded = unsafe {
            SetFileInformationByHandle(
                temporary_file.as_raw_handle() as Handle,
                FILE_RENAME_INFO_CLASS,
                info.cast(),
                size as u32,
            )
        };
        if succeeded == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub(super) fn remove_temporary(file: &File) -> io::Result<()> {
        let disposition = FileDispositionInfo { delete_file: 1 };
        let succeeded = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle() as Handle,
                FILE_DISPOSITION_INFO_CLASS,
                (&disposition as *const FileDispositionInfo).cast(),
                size_of::<FileDispositionInfo>() as u32,
            )
        };
        if succeeded == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

fn heading_level(source: &str, block: &Block) -> Result<usize> {
    let lines = line_table(source);
    let line = lines
        .get(block.line_start.saturating_sub(1) as usize)
        .ok_or_else(|| Error::UnsafePatch("heading start is outside the source".into()))?;
    let text = source
        .get(line.0..line.1)
        .ok_or_else(|| Error::UnsafePatch("heading line is outside the source".into()))?;
    let trimmed = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .trim_start_matches(' ');
    let atx = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if (1..=6).contains(&atx)
        && trimmed
            .as_bytes()
            .get(atx)
            .is_none_or(|byte| byte.is_ascii_whitespace())
    {
        return Ok(atx);
    }
    let underline = lines
        .get(block.line_end.saturating_sub(1) as usize)
        .and_then(|line| source.get(line.0..line.1))
        .unwrap_or("")
        .trim();
    if !underline.is_empty() && underline.bytes().all(|byte| byte == b'=') {
        Ok(1)
    } else if !underline.is_empty() && underline.bytes().all(|byte| byte == b'-') {
        Ok(2)
    } else {
        Err(Error::UnsafePatch(
            "could not determine the selected heading level".into(),
        ))
    }
}

fn extracted_subtree_span(source: &str, analysis: &Analysis, root: usize) -> Result<Range<usize>> {
    let block = analysis
        .blocks
        .get(root)
        .ok_or_else(|| Error::BlockGone("source block is missing".into()))?;
    let root_span = block_span(source, block, true)?;
    let mut end = root_span.end;
    for ordinal in descendants(analysis, root) {
        let nested = analysis
            .blocks
            .get(ordinal)
            .ok_or_else(|| Error::UnsafePatch("nested block is missing".into()))?;
        end = end.max(block_span(source, nested, true)?.end);
    }
    Ok(root_span.start..end)
}

fn extracted_fragment(
    source: &str,
    analysis: &Analysis,
    root_ordinal: usize,
    anchor: &str,
    newline: &str,
) -> Result<(String, usize)> {
    let root = analysis
        .blocks
        .get(root_ordinal)
        .ok_or_else(|| Error::BlockGone("source block is missing".into()))?;
    let nested = descendants(analysis, root_ordinal);
    if root.kind != "heading" {
        let span = extracted_subtree_span(source, analysis, root_ordinal)?;
        return Ok((
            block_fragment(source, span, analysis, root, anchor, newline)?,
            0,
        ));
    }
    let source_level = heading_level(source, root)?;
    let Some(first) = nested
        .first()
        .and_then(|ordinal| analysis.blocks.get(*ordinal))
    else {
        return Ok((String::new(), source.len()));
    };
    let Some(last) = nested
        .last()
        .and_then(|ordinal| analysis.blocks.get(*ordinal))
    else {
        return Ok((String::new(), source.len()));
    };
    let start = first.byte_start as usize;
    let end = block_span(source, last, true)?.end;
    let mut fragment = source
        .get(start..end)
        .ok_or_else(|| Error::UnsafePatch("extracted block range is invalid".into()))?
        .to_string();
    let lines = line_table(source);
    let mut patches = Vec::new();
    for ordinal in nested.iter().copied() {
        let block = &analysis.blocks[ordinal];
        if block.kind != "heading" {
            continue;
        }
        let line = lines
            .get(block.line_start.saturating_sub(1) as usize)
            .ok_or_else(|| Error::UnsafePatch("nested heading is outside the source".into()))?;
        let text = source
            .get(line.0..line.1)
            .ok_or_else(|| Error::UnsafePatch("nested heading line is invalid".into()))?;
        let indent = text.len() - text.trim_start_matches(' ').len();
        let hashes = text[indent..]
            .bytes()
            .take_while(|byte| *byte == b'#')
            .count();
        if hashes == 0 {
            continue;
        }
        let level = hashes.saturating_sub(source_level).saturating_add(1);
        if !(1..=6).contains(&level) {
            return Err(Error::UnsafePatch(
                "nested heading levels cannot be shifted safely".into(),
            ));
        }
        if level != hashes {
            patches.push(LinkPatch {
                range: line.0 - start + indent..line.0 - start + indent + hashes,
                replacement: "#".repeat(level),
            });
        }
    }
    fragment = apply_patches(&fragment, &patches)?;
    Ok((fragment, start))
}

fn title_skeleton_with_anchor(
    skeleton: &str,
    title: &str,
    anchor: &str,
    fallback_newline: &str,
) -> Result<String> {
    if title.trim().is_empty() || title.contains(['\r', '\n']) {
        return Err(Error::InvalidPath(title.to_string()));
    }
    let analysis = analyze(skeleton);
    let newline = if skeleton.contains(['\r', '\n']) {
        let offsets = SourceOffsetMap::new(skeleton.as_bytes())
            .map_err(|error| Error::UnsafePatch(error.to_string()))?;
        line_ending_text(&offsets)
    } else {
        fallback_newline
    };
    let headings = analysis
        .blocks
        .iter()
        .filter(|block| {
            block.kind == "heading"
                && block.enclosing_headings.len() == 1
                && block.heading_path.as_deref() == Some(title)
        })
        .collect::<Vec<_>>();
    let [heading] = headings.as_slice() else {
        if !headings.is_empty() {
            return Err(Error::BlockAmbiguous(
                "constructor skeleton has multiple title headings".into(),
            ));
        }
        let (bom, body) = skeleton
            .strip_prefix('\u{feff}')
            .map_or(("", skeleton), |body| ("\u{feff}", body));
        return Ok(format!(
            "{bom}# {title}{newline}^{anchor}{newline}{newline}{body}"
        ));
    };
    if heading.anchor.is_some() {
        return if primary_anchor(heading)
            .is_some_and(|existing| existing.eq_ignore_ascii_case(anchor))
        {
            Ok(skeleton.to_string())
        } else {
            Err(Error::DuplicateAnchor(
                "constructor title heading already has a different or duplicate anchor".into(),
            ))
        };
    }
    let lines = line_table(skeleton);
    let line = lines
        .get(heading.line_start.saturating_sub(1) as usize)
        .ok_or_else(|| Error::UnsafePatch("constructor title line is invalid".into()))?;
    let marker = if line.2 > line.1 {
        format!("^{anchor}{newline}")
    } else {
        format!("{newline}^{anchor}")
    };
    let offsets = SourceOffsetMap::new(skeleton.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    offsets
        .apply_source_edit(line.2..line.2, &marker)
        .map_err(|error| Error::UnsafePatch(error.to_string()))
}

fn append_extracted_fragment(
    skeleton: &str,
    fragment: &str,
    fallback_newline: &str,
) -> Result<(String, usize)> {
    if fragment.is_empty() {
        return Ok((skeleton.to_string(), skeleton.len()));
    }
    let newline = if skeleton.contains(['\r', '\n']) {
        let offsets = SourceOffsetMap::new(skeleton.as_bytes())
            .map_err(|error| Error::UnsafePatch(error.to_string()))?;
        line_ending_text(&offsets)
    } else {
        fallback_newline
    };
    let line_breaks = line_break_count_at_end(skeleton);
    let prefix_len = if skeleton.trim_matches('\u{feff}').is_empty() {
        0
    } else {
        match line_breaks {
            0 => newline.len() * 2,
            1 => newline.len(),
            _ => 0,
        }
    };
    let prefix = if prefix_len == 0 {
        String::new()
    } else {
        newline.repeat(prefix_len / newline.len())
    };
    let suffix =
        if skeleton.trim_matches('\u{feff}').is_empty() || line_break_count_at_end(skeleton) > 0 {
            newline
        } else {
            ""
        };
    let start = skeleton.len() + prefix.len();
    Ok((format!("{skeleton}{prefix}{fragment}{suffix}"), start))
}

fn source_embed_replacement(
    source: &str,
    root: &Block,
    span: &Range<usize>,
    title: &str,
    newline: &str,
) -> Result<String> {
    let embed = format!("![[{title}]]");
    if root.kind != "heading" {
        let extracted = source
            .get(span.clone())
            .ok_or_else(|| Error::UnsafePatch("source block range is invalid".into()))?;
        let ending = if extracted.ends_with("\r\n") {
            "\r\n"
        } else if extracted.ends_with('\r') {
            "\r"
        } else if extracted.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        return Ok(format!("{embed}{ending}"));
    }
    let heading_span = block_span(source, root, true)?;
    let heading = source
        .get(heading_span)
        .ok_or_else(|| Error::UnsafePatch("source heading range is invalid".into()))?;
    let after_heading = if heading.ends_with(['\r', '\n']) {
        newline
    } else {
        // A heading with descendants necessarily has a following line terminator.
        return Err(Error::UnsafePatch(
            "source heading has no line ending".into(),
        ));
    };
    Ok(format!("{heading}{after_heading}{embed}{newline}"))
}

/// Plans an extraction into a new note. `skeleton` is the already rendered constructor
/// body; this function owns the Markdown ranges, links, destination write and journal.
pub fn plan_block_extract(
    vault: &Vault,
    catalog: &Catalog,
    reader: &IndexReader,
    request: BlockExtractRequest,
) -> Result<BlockExtractPlan> {
    let BlockExtractRequest {
        source,
        destination,
        title,
        skeleton,
        expected_source,
    } = request;
    validate_new_note_path(vault.root(), &destination)?;
    let source_file = vault.read_note(&source.note)?;
    if source_file.revision.hash != expected_source.hash {
        return Err(Error::StalePlan("source revision is stale".into()));
    }
    let indexed_source = reader
        .indexed_note_revision(&source.note)?
        .ok_or_else(|| Error::StalePlan("the index has no source revision".into()))?;
    if indexed_source.hash != source_file.revision.hash {
        return Err(Error::StalePlan(
            "the index is behind the source; retry after indexing catches up".into(),
        ));
    }
    let source_text = source_file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(source.note.clone()))?;
    let selected = select_block(&source.note, source_text, catalog, &source.block_id)?;
    let root = &selected.analysis.blocks[selected.ordinal];
    let span = extracted_subtree_span(source_text, &selected.analysis, selected.ordinal)?;
    let nested_ordinals = descendants(&selected.analysis, selected.ordinal);
    let subtree_ordinals = std::iter::once(selected.ordinal)
        .chain(nested_ordinals.iter().copied())
        .collect::<Vec<_>>();
    if subtree_ordinals.iter().any(|ordinal| {
        selected.analysis.blocks[*ordinal].anchor.is_some()
            && selected.analysis.blocks[*ordinal].anchor_status
                != Some(crate::markdown::AnchorStatus::Primary)
    }) {
        return Err(Error::DuplicateAnchor(
            "the extracted subtree contains a duplicate authored anchor".into(),
        ));
    }
    let source_anchor = match (root.anchor.as_deref(), root.anchor_status) {
        (Some(anchor), Some(crate::markdown::AnchorStatus::Primary)) => Some(anchor.to_string()),
        (Some(_), _) => {
            return Err(Error::DuplicateAnchor(
                "the selected block has a duplicate authored anchor".into(),
            ));
        }
        _ => None,
    };
    let fingerprint = selected
        .fingerprints
        .get(selected.ordinal)
        .ok_or_else(|| Error::UnsafePatch("source block fingerprint is missing".into()))?;
    let destination_analysis = analyze(&skeleton);
    let anchor = source_anchor.clone().unwrap_or(unique_move_anchor(
        fingerprint,
        &selected.analysis,
        selected.ordinal,
        &destination_analysis,
    )?);
    let block_ids = catalog.identities_or_provisional(&selected.fingerprints)?;
    let children = nested_ordinals
        .iter()
        .map(|ordinal| MovedChild {
            block_id: block_ids[*ordinal].clone(),
            fingerprint: selected.fingerprints[*ordinal].clone(),
            anchor: primary_anchor(&selected.analysis.blocks[*ordinal]).map(str::to_string),
        })
        .collect::<Vec<_>>();
    for nested in children.iter().filter_map(|child| child.anchor.as_deref()) {
        if destination_analysis.blocks.iter().any(|block| {
            block
                .anchor
                .as_deref()
                .is_some_and(|existing| existing.eq_ignore_ascii_case(nested))
        }) {
            return Err(Error::DuplicateAnchor(
                "constructor skeleton already contains an extracted block anchor".into(),
            ));
        }
    }
    let source_headings = subtree_ordinals
        .iter()
        .filter_map(|ordinal| {
            let block = &selected.analysis.blocks[*ordinal];
            (block.kind == "heading")
                .then(|| block.heading_path.clone())
                .flatten()
        })
        .collect::<Vec<_>>();
    let root_heading_path = root.heading_path.clone().unwrap_or_else(|| title.clone());
    let extracted_headings = source_headings
        .into_iter()
        .map(|source_path| {
            let destination_path = source_path
                .strip_prefix(&root_heading_path)
                .and_then(|rest| rest.strip_prefix('#'))
                .map_or_else(|| title.clone(), |suffix| format!("{title}#{suffix}"));
            ExtractedHeading {
                source: source_path,
                destination: destination_path,
            }
        })
        .collect::<Vec<_>>();
    let link_context = ExtractedLinkContext {
        source_note: source.note.clone(),
        destination: destination.clone(),
        anchors: source_anchor
            .iter()
            .chain(children.iter().filter_map(|child| child.anchor.as_ref()))
            .cloned()
            .collect(),
        headings: extracted_headings.clone(),
    };
    let offsets = SourceOffsetMap::new(source_text.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    let newline = line_ending_text(&offsets);
    let (mut fragment, _) = extracted_fragment(
        source_text,
        &selected.analysis,
        selected.ordinal,
        &anchor,
        newline,
    )?;
    if !fragment.is_empty() {
        fragment = qualify_extracted_self_links(vault, &fragment, &link_context)?;
    }
    let rendered_skeleton = if root.kind == "heading" {
        title_skeleton_with_anchor(&skeleton, &title, &anchor, newline)?
    } else {
        skeleton.to_string()
    };
    let (destination_after, content_start) =
        append_extracted_fragment(&rendered_skeleton, &fragment, newline)?;
    let destination_after_hash = hash(&destination_after);

    let source_patches = matching_extracted_link_patches(
        vault,
        &source.note,
        source_text,
        &link_context,
        Some(&span),
    );
    let source_after_refs = apply_patches(source_text, &source_patches)?;
    let source_after_analysis = analyze(&source_after_refs);
    let source_after_selected =
        select_block(&source.note, &source_after_refs, catalog, &source.block_id)?;
    let after_root = &source_after_analysis.blocks[source_after_selected.ordinal];
    let after_span = extracted_subtree_span(
        &source_after_refs,
        &source_after_analysis,
        source_after_selected.ordinal,
    )?;
    let replacement_range = after_span;
    let replacement = source_embed_replacement(
        &source_after_refs,
        after_root,
        &replacement_range,
        &title,
        line_ending_text(
            &SourceOffsetMap::new(source_after_refs.as_bytes())
                .map_err(|error| Error::UnsafePatch(error.to_string()))?,
        ),
    )?;
    let source_after_remove = SourceOffsetMap::new(source_after_refs.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?
        .apply_source_edit(replacement_range, &replacement)
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;

    let mut referrer_paths = reader
        .backlinks(vault, &source.note)?
        .into_iter()
        .map(|backlink| backlink.source_path)
        .collect::<std::collections::BTreeSet<_>>();
    referrer_paths.insert(source.note.clone());
    let mut referrers = Vec::new();
    let mut referrer_summaries = Vec::new();
    for note in referrer_paths {
        let file = if note == source.note {
            &source_file
        } else {
            let indexed = reader
                .indexed_note_revision(&note)?
                .ok_or_else(|| Error::StalePlan(format!("the index no longer has '{note}'")))?;
            let file = vault.read_note(&note)?;
            if file.revision.hash != indexed.hash {
                return Err(Error::StalePlan(format!(
                    "the index is behind '{note}'; retry after indexing catches up"
                )));
            }
            let Some(text) = file.text() else {
                return Err(Error::InvalidEncoding(note));
            };
            let patches = matching_extracted_link_patches(vault, &note, text, &link_context, None);
            if patches.is_empty() {
                continue;
            }
            let after = apply_patches(text, &patches)?;
            referrer_summaries.push(BlockMoveReferrer {
                note: note.clone(),
                revision: file.revision.clone(),
            });
            referrers.push(NoteRewrite {
                note,
                before_hash: file.revision.hash,
                after_hash: hash(&after),
                after,
                done: false,
                skipped: None,
            });
            continue;
        };
        if !source_patches.is_empty() {
            referrer_summaries.push(BlockMoveReferrer {
                note: source.note.clone(),
                revision: file.revision.clone(),
            });
        }
    }
    referrer_summaries.sort_by(|left, right| left.note.cmp(&right.note));

    let move_id = Uuid::new_v4().to_string();
    let moved_anchors = source_anchor
        .iter()
        .chain(children.iter().filter_map(|child| child.anchor.as_ref()))
        .cloned()
        .collect::<Vec<_>>();
    let sweep_pending = !moved_anchors.is_empty() || !extracted_headings.is_empty();
    let journal = MoveJournal {
        version: JOURNAL_VERSION,
        move_id: move_id.clone(),
        source: source.note.clone(),
        source_block_id: source.block_id.clone(),
        destination: destination.clone(),
        anchor,
        source_anchor,
        will_make_portable: root.kind != "heading" && root.anchor.is_none(),
        source_fingerprint: fingerprint.clone(),
        source_block_hash: hash(source_text[span.clone()].trim_end()),
        children,
        destination_before_hash: String::new(),
        destination_after_hash,
        destination_after,
        destination_written: false,
        destination_create_only: true,
        extracted_headings,
        extracted_content_start: Some(content_start),
        keep_source_heading: root.kind == "heading",
        source_before_hash: source_file.revision.hash.clone(),
        source_after_refs_hash: hash(&source_after_refs),
        source_after_refs,
        source_after_remove_hash: hash(&source_after_remove),
        source_after_remove,
        source_refs_written: false,
        source_refs_skipped: None,
        source_removed: false,
        identity_transitioned: false,
        identity_error: None,
        identity_attempts: 0,
        referrers,
        sweep_pending,
        sweep_error: None,
        sweep_referrers: Vec::new(),
    };
    Ok(BlockExtractPlan {
        summary: BlockExtractPlanSummary {
            move_id,
            source: source.clone(),
            destination: destination.clone(),
            title: title.clone(),
            source_revision: source_file.revision,
            referrers: referrer_summaries,
        },
        journal,
    })
}

/// Commits an extraction plan through the same roll-forward block journal as a move.
pub fn commit_block_extract(
    vault: &Vault,
    catalog: &Catalog,
    journal_dir: &Path,
    plan: BlockExtractPlan,
) -> Result<BlockMoveReport> {
    validate_journal_dir(vault.root(), journal_dir)?;
    for (path, expected) in std::iter::once((
        plan.summary.source.note.as_str(),
        &plan.summary.source_revision,
    ))
    .chain(
        plan.summary
            .referrers
            .iter()
            .filter(|referrer| referrer.note != plan.summary.source.note)
            .map(|referrer| (referrer.note.as_str(), &referrer.revision)),
    ) {
        let current = vault.read_note(path)?;
        if current.revision.hash != expected.hash {
            return Err(Error::StalePlan(format!(
                "'{path}' changed after extraction was planned; review a new plan"
            )));
        }
    }
    validate_new_note_path(vault.root(), &plan.summary.destination)?;
    let mut journal = plan.journal;
    validate_journal_paths(vault.root(), &journal)?;
    save_journal(journal_dir, &journal)?;
    drive_journal(vault, journal_dir, catalog, &mut journal, None)
}

/// Plans a cross-note block move without writing files. The caller has crossed an index
/// barrier; this plan captures its indexed referrer set and each candidate's disk revision.
pub fn plan_block_move(
    vault: &Vault,
    catalog: &Catalog,
    reader: &IndexReader,
    source: &BlockRef,
    destination: BlockMoveDestination,
    expected_source: &Revision,
    expected_destination: &Revision,
) -> Result<BlockMovePlan> {
    if !is_note(Path::new(&destination.note)) {
        return Err(Error::NotANote(destination.note.clone()));
    }
    let source_file = vault.read_note(&source.note)?;
    let destination_file = vault.read_note(&destination.note)?;
    let source_note_path = vault.root().join(&source.note);
    let source_path = source_note_path
        .canonicalize()
        .map_err(|source| Error::Io {
            path: source_note_path,
            source,
        })?;
    let destination_note_path = vault.root().join(&destination.note);
    let destination_path = destination_note_path
        .canonicalize()
        .map_err(|source| Error::Io {
            path: destination_note_path,
            source,
        })?;
    if source_path == destination_path {
        return Err(Error::UnsafePatch(
            "moves within one note must use an editor transaction".into(),
        ));
    }
    if source_file.revision.hash != expected_source.hash {
        return Err(Error::StalePlan("source revision is stale".into()));
    }
    if destination_file.revision.hash != expected_destination.hash {
        return Err(Error::StalePlan("destination revision is stale".into()));
    }
    let source_text = source_file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(source.note.clone()))?;
    let destination_text = destination_file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(destination.note.clone()))?;
    catalog.refresh()?;
    let selected = select_block(&source.note, source_text, catalog, &source.block_id)?;
    let block = selected
        .analysis
        .blocks
        .get(selected.ordinal)
        .ok_or_else(|| Error::BlockGone("source block is missing".into()))?;
    if block.kind == "heading" {
        return Err(Error::UnsafePatch(
            "headings cannot be moved as blocks".into(),
        ));
    }
    let destination_analysis = analyze(destination_text);
    let ids = catalog.identities_or_provisional(&selected.fingerprints)?;
    let children = descendants(&selected.analysis, selected.ordinal)
        .into_iter()
        .map(|ordinal| MovedChild {
            block_id: ids[ordinal].clone(),
            fingerprint: selected.fingerprints[ordinal].clone(),
            anchor: primary_anchor(&selected.analysis.blocks[ordinal]).map(str::to_string),
        })
        .collect::<Vec<_>>();
    for anchor in children.iter().filter_map(|child| child.anchor.as_deref()) {
        if destination_analysis.blocks.iter().any(|candidate| {
            candidate
                .anchor
                .as_deref()
                .is_some_and(|other| other.eq_ignore_ascii_case(anchor))
        }) {
            return Err(Error::DuplicateAnchor(
                "destination already contains an authored anchor from inside this block".into(),
            ));
        }
    }
    let source_span = block_span(source_text, block, true)?;
    let existing_anchor = match (block.anchor.as_deref(), block.anchor_status) {
        (Some(anchor), Some(crate::markdown::AnchorStatus::Primary)) => Some(anchor.to_string()),
        (Some(_), _) => {
            return Err(Error::DuplicateAnchor(
                "source block has a duplicate authored anchor".into(),
            ));
        }
        _ => None,
    };
    let fingerprint = selected
        .fingerprints
        .get(selected.ordinal)
        .ok_or_else(|| Error::UnsafePatch("source block fingerprint is missing".into()))?;
    let anchor = if let Some(anchor) = existing_anchor.as_ref() {
        if destination_analysis.blocks.iter().any(|candidate| {
            candidate
                .anchor
                .as_deref()
                .is_some_and(|other| other.eq_ignore_ascii_case(anchor))
        }) {
            return Err(Error::DuplicateAnchor(
                "destination already contains this authored anchor".into(),
            ));
        }
        anchor.clone()
    } else {
        unique_move_anchor(
            fingerprint,
            &selected.analysis,
            selected.ordinal,
            &destination_analysis,
        )?
    };
    let will_make_portable = existing_anchor.is_none();
    let source_offsets = SourceOffsetMap::new(source_text.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    let mut fragment = block_fragment(
        source_text,
        source_span.clone(),
        &selected.analysis,
        block,
        &anchor,
        line_ending_text(&source_offsets),
    )?;
    // Links to a generated anchor do not exist yet: only authored ones are rewritten.
    let moved_anchors = existing_anchor
        .iter()
        .chain(children.iter().filter_map(|child| child.anchor.as_ref()))
        .cloned()
        .collect::<Vec<_>>();
    let patches = matching_link_patches(
        vault,
        &source.note,
        &fragment,
        &source.note,
        &destination.note,
        &moved_anchors,
        None,
    );
    let moved_block_rewrites = !patches.is_empty();
    fragment = apply_patches(&fragment, &patches)?;

    let source_patches = matching_link_patches(
        vault,
        &source.note,
        source_text,
        &source.note,
        &destination.note,
        &moved_anchors,
        Some(&source_span),
    );
    let destination_patches = matching_link_patches(
        vault,
        &destination.note,
        destination_text,
        &source.note,
        &destination.note,
        &moved_anchors,
        None,
    );
    let destination_at = note_block_insertion(
        destination_text,
        &destination_analysis,
        catalog,
        &destination,
    )?;
    let source_after_refs = apply_patches(source_text, &source_patches)?;
    let destination_after_refs = apply_patches(destination_text, &destination_patches)?;
    let removal = removal_range(source_text, &source_span);
    let source_start = shift_before(removal.start, &source_patches);
    let source_end = shift_before(removal.end, &source_patches);
    let offsets = SourceOffsetMap::new(source_after_refs.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    let source_after_remove = offsets
        .apply_source_edit(source_start..source_end, "")
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    let destination_at = shift_before(destination_at, &destination_patches);
    let destination_offsets = SourceOffsetMap::new(destination_after_refs.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    let destination_after = insert_block_text(
        &destination_after_refs,
        destination_at,
        &fragment,
        line_ending_text(&destination_offsets),
    )?;

    let mut referrers = Vec::new();
    let mut referrer_summaries = Vec::new();
    if !destination_patches.is_empty() || moved_block_rewrites {
        referrer_summaries.push(BlockMoveReferrer {
            note: destination.note.clone(),
            revision: destination_file.revision.clone(),
        });
    }
    if !source_patches.is_empty() {
        referrer_summaries.push(BlockMoveReferrer {
            note: source.note.clone(),
            revision: source_file.revision.clone(),
        });
    }
    for (note, revision) in indexed_referrers(reader, vault, &source.note, &moved_anchors)? {
        if note == source.note || note == destination.note {
            continue;
        }
        let file = vault.read_note(&note)?;
        if file.revision.hash != revision.hash {
            return Err(Error::StalePlan(format!(
                "the index is behind '{note}'; retry after indexing catches up"
            )));
        }
        let Some(text) = file.text() else {
            return Err(Error::InvalidEncoding(note));
        };
        let patches = matching_link_patches(
            vault,
            &note,
            text,
            &source.note,
            &destination.note,
            &moved_anchors,
            None,
        );
        if patches.is_empty() {
            continue;
        }
        let after = apply_patches(text, &patches)?;
        referrer_summaries.push(BlockMoveReferrer {
            note: note.clone(),
            revision: file.revision.clone(),
        });
        referrers.push(NoteRewrite {
            note,
            before_hash: file.revision.hash,
            after_hash: hash(&after),
            after,
            done: false,
            skipped: None,
        });
    }
    referrer_summaries.sort_by(|a, b| a.note.cmp(&b.note));
    let move_id = Uuid::new_v4().to_string();
    let journal = MoveJournal {
        version: JOURNAL_VERSION,
        move_id: move_id.clone(),
        source: source.note.clone(),
        source_block_id: source.block_id.clone(),
        destination: destination.note.clone(),
        anchor: anchor.clone(),
        source_anchor: existing_anchor.clone(),
        will_make_portable,
        source_fingerprint: fingerprint.clone(),
        source_block_hash: hash(source_text[source_span.clone()].trim_end()),
        children,
        destination_before_hash: destination_file.revision.hash.clone(),
        destination_after_hash: hash(&destination_after),
        destination_after,
        destination_written: false,
        destination_create_only: false,
        extracted_headings: Vec::new(),
        extracted_content_start: None,
        keep_source_heading: false,
        source_before_hash: source_file.revision.hash.clone(),
        source_after_refs_hash: hash(&source_after_refs),
        source_after_refs,
        source_after_remove_hash: hash(&source_after_remove),
        source_after_remove,
        source_refs_written: false,
        source_refs_skipped: None,
        source_removed: false,
        identity_transitioned: false,
        identity_error: None,
        identity_attempts: 0,
        referrers,
        sweep_pending: !moved_anchors.is_empty(),
        sweep_error: None,
        sweep_referrers: Vec::new(),
    };
    Ok(BlockMovePlan {
        summary: BlockMovePlanSummary {
            move_id,
            source: source.clone(),
            destination,
            source_revision: source_file.revision,
            destination_revision: destination_file.revision,
            anchor,
            will_make_portable,
            referrers: referrer_summaries,
        },
        journal,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _vault_dir: tempfile::TempDir,
        _local_dir: tempfile::TempDir,
        vault: Vault,
        catalog: Catalog,
        index: crate::index::Index,
        source: BlockRef,
        source_revision: Revision,
        destination_revision: Revision,
        journal_dir: PathBuf,
    }

    impl Fixture {
        fn plan(
            &self,
            source: &BlockRef,
            destination: BlockMoveDestination,
            source_revision: &Revision,
            destination_revision: &Revision,
        ) -> Result<BlockMovePlan> {
            let reader = self.index.reader()?;
            plan_block_move(
                &self.vault,
                &self.catalog,
                &reader,
                source,
                destination,
                source_revision,
                destination_revision,
            )
        }
    }

    fn fixture(with_referrers: bool) -> Fixture {
        let vault_dir = tempfile::tempdir().unwrap();
        let local_dir = tempfile::tempdir().unwrap();
        let source =
            "Before.\n\nMoved text with [[#^block-a]] ^block-a\n\nSee [[Source#^block-a]].\n";
        let destination = "Destination note.\n\nSee [[Source#^block-a|old]].\n";
        fs::write(vault_dir.path().join("Source.md"), source).unwrap();
        fs::write(vault_dir.path().join("Destination.md"), destination).unwrap();
        if with_referrers {
            fs::write(
                vault_dir.path().join("Referrer.md"),
                "[[Source#^block-a|alias]] and ![[Source#^block-a]].\n",
            )
            .unwrap();
        }
        let vault = Vault::open(vault_dir.path()).unwrap();
        let catalog = Catalog::open(
            vault_dir.path(),
            &local_dir.path().join("catalog-device.json"),
        )
        .unwrap();
        let source_text = vault.read_note("Source.md").unwrap();
        let text = source_text.text().unwrap();
        let analysis = analyze(text);
        let fingerprints = crate::metadata::block_fingerprints("Source.md", text, &analysis);
        let ordinal = analysis
            .blocks
            .iter()
            .position(|block| block.anchor.as_deref() == Some("block-a"))
            .unwrap();
        let source_id = catalog.mint_identity(&fingerprints[ordinal]).unwrap();
        let destination_revision = vault.read_note("Destination.md").unwrap().revision;
        let (mut index, _) =
            crate::index::Index::open(&local_dir.path().join("index.sqlite")).unwrap();
        index.sync_with_catalog(&vault, &catalog).unwrap();
        let journal_dir = local_dir.path().join("move-journals");
        Fixture {
            _vault_dir: vault_dir,
            _local_dir: local_dir,
            vault,
            catalog,
            index,
            source: BlockRef {
                note: "Source.md".into(),
                block_id: source_id,
            },
            source_revision: source_text.revision,
            destination_revision,
            journal_dir,
        }
    }

    fn destination() -> BlockMoveDestination {
        BlockMoveDestination {
            note: "Destination.md".into(),
            position: BlockMovePosition::EndOfNote,
        }
    }

    #[test]
    fn extract_heading_to_new_note_shifts_headings_heals_links_and_keeps_block_ids() {
        let vault_dir = tempfile::tempdir().unwrap();
        let local_dir = tempfile::tempdir().unwrap();
        let source_text = concat!(
            "## Alpha\r\n\r\n",
            "### Beta\r\n\r\n",
            "Inner text with [[#Other]] ^inside\r\n\r\n",
            "## Other\r\n\r\n",
            "Keep this.\r\n",
        );
        fs::write(vault_dir.path().join("Source.md"), source_text).unwrap();
        fs::write(
            vault_dir.path().join("Referrer.md"),
            "[[Source#Alpha#Beta]] and [[Source#^inside]]. [Heading](Source.md#Alpha#Beta) [Block](Source.md#^inside).\n",
        )
        .unwrap();
        let vault = Vault::open(vault_dir.path()).unwrap();
        let catalog = Catalog::open(
            vault_dir.path(),
            &local_dir.path().join("catalog-device.json"),
        )
        .unwrap();
        let analysis = analyze(source_text);
        let fingerprints = crate::metadata::block_fingerprints("Source.md", source_text, &analysis);
        let root_ordinal = analysis
            .blocks
            .iter()
            .position(|block| block.heading_path.as_deref() == Some("Alpha"))
            .unwrap();
        let moved_ordinals = std::iter::once(root_ordinal)
            .chain(descendants(&analysis, root_ordinal))
            .collect::<Vec<_>>();
        let source_ids = moved_ordinals
            .iter()
            .map(|ordinal| catalog.mint_identity(&fingerprints[*ordinal]).unwrap())
            .collect::<Vec<_>>();
        let source_file = vault.read_note("Source.md").unwrap();
        assert!(source_file.text().unwrap().contains('\r'));
        let (mut index, _) =
            crate::index::Index::open(&local_dir.path().join("index.sqlite")).unwrap();
        index.sync_with_catalog(&vault, &catalog).unwrap();
        let reader = index.reader().unwrap();
        let source = BlockRef {
            note: "Source.md".into(),
            block_id: source_ids[0].clone(),
        };
        let journal_dir = local_dir.path().join("move-journals");

        let plan = plan_block_extract(
            &vault,
            &catalog,
            &reader,
            BlockExtractRequest {
                source: source.clone(),
                destination: "Folder Name/Alpha.md".into(),
                title: "Alpha".into(),
                skeleton: "# Alpha\n\n".into(),
                expected_source: source_file.revision.clone(),
            },
        )
        .unwrap();
        assert!(
            plan.journal.destination_after.contains('\r'),
            "{:?}",
            plan.journal.destination_after
        );
        let report = commit_block_extract(&vault, &catalog, &journal_dir, plan).unwrap();

        assert_eq!(report.state, BlockMoveState::Completed);
        let source_after = fs::read_to_string(vault.root().join("Source.md")).unwrap();
        let destination_after =
            fs::read_to_string(vault.root().join("Folder Name/Alpha.md")).unwrap();
        let referrer_after = fs::read_to_string(vault.root().join("Referrer.md")).unwrap();
        assert!(source_after.contains("## Alpha\r\n\r\n![[Alpha]]"));
        assert!(source_after.contains("## Other\r\n\r\nKeep this."));
        assert!(!source_after.contains("Inner text"));
        assert!(destination_after.contains("# Alpha"));
        assert!(
            destination_after.contains("## Beta\r\n"),
            "{destination_after:?}"
        );
        assert!(!destination_after.contains("### Beta"));
        assert!(!destination_after.contains("## Other"));
        assert!(destination_after.contains("[[Source#Other]]"));
        assert!(referrer_after.contains("[[Folder Name/Alpha#Alpha#Beta]]"));
        assert!(referrer_after.contains("[[Folder Name/Alpha#^inside]]"));
        assert!(referrer_after.contains("[Heading](Folder%20Name/Alpha.md#Alpha#Beta)"));
        assert!(referrer_after.contains("[Block](Folder%20Name/Alpha.md#^inside)"));

        let destination_analysis = analyze(&destination_after);
        let destination_fingerprints = crate::metadata::block_fingerprints(
            "Folder Name/Alpha.md",
            &destination_after,
            &destination_analysis,
        );
        let source_after_analysis = analyze(&source_after);
        let source_after_fingerprints =
            crate::metadata::block_fingerprints("Source.md", &source_after, &source_after_analysis);
        let source_placeholder = source_after_analysis
            .blocks
            .iter()
            .position(|block| block.heading_path.as_deref() == Some("Alpha"))
            .unwrap();
        let placeholder_id = catalog
            .identity_for(&source_after_fingerprints[source_placeholder])
            .unwrap()
            .unwrap();
        assert_ne!(
            catalog.resolve_identity(&placeholder_id).unwrap(),
            source_ids[0]
        );
        let mut journal = load_journal(vault.root(), &journal_dir, &report.move_id).unwrap();
        journal.identity_transitioned = false;
        record_identity_transition(vault.root(), &catalog, &journal).unwrap();
        assert_ne!(
            catalog
                .resolve_identity(
                    &catalog
                        .identity_for(&source_after_fingerprints[source_placeholder])
                        .unwrap()
                        .unwrap(),
                )
                .unwrap(),
            catalog.resolve_identity(&source_ids[0]).unwrap()
        );
        for (ordinal, source_id) in moved_ordinals.iter().zip(source_ids.iter()) {
            let source_identity = catalog.resolve_identity(source_id).unwrap();
            let destination_ordinal = destination_analysis
                .blocks
                .iter()
                .enumerate()
                .find_map(|(candidate, block)| {
                    let same_block = if let Some(anchor) =
                        analysis.blocks[*ordinal].anchor.as_deref()
                    {
                        block.anchor.as_deref() == Some(anchor)
                    } else if analysis.blocks[*ordinal].kind == "heading" {
                        block.kind == "heading"
                            && block.heading_path.as_deref().is_some_and(|path| {
                                path.ends_with(
                                    analysis.blocks[*ordinal]
                                        .heading_path
                                        .as_deref()
                                        .unwrap()
                                        .rsplit('#')
                                        .next()
                                        .unwrap(),
                                )
                            })
                    } else {
                        destination_after[destination_analysis.blocks[candidate].byte_start as usize
                            ..destination_analysis.blocks[candidate].byte_end as usize]
                            .contains("unused")
                    };
                    same_block.then_some(candidate)
                })
                .unwrap();
            let destination_identity = catalog
                .identity_for(&destination_fingerprints[destination_ordinal])
                .unwrap()
                .unwrap();
            assert_eq!(
                catalog.resolve_identity(&destination_identity).unwrap(),
                source_identity
            );
        }

        let fresh_vault = Vault::open(vault.root()).unwrap();
        assert_eq!(
            fresh_vault
                .resolve_link("Alpha")
                .map(|entry| entry.path.as_str()),
            Some("Folder Name/Alpha.md")
        );
        assert_eq!(
            fresh_vault
                .resolve_link(&crate::markdown::link_name(
                    "Folder%20Name/Alpha.md",
                    crate::markdown::LinkKind::Markdown,
                ))
                .map(|entry| entry.path.as_str()),
            Some("Folder Name/Alpha.md")
        );
        index.sync_with_catalog(&fresh_vault, &catalog).unwrap();
        let reader = index.reader().unwrap();
        let beta_line = destination_analysis
            .blocks
            .iter()
            .find(|block| block.heading_path.as_deref() == Some("Alpha#Beta"))
            .unwrap()
            .line_start;
        assert_eq!(
            reader
                .fragment_line("Folder Name/Alpha.md", "Alpha#Beta")
                .unwrap(),
            Some(beta_line)
        );
        assert!(
            reader
                .fragment_line("Folder Name/Alpha.md", "^inside")
                .unwrap()
                .is_some()
        );
        let sweep = sweep_block_move(&fresh_vault, &reader, &journal_dir, &report.move_id).unwrap();
        assert!(!sweep.sweep_pending);
        assert!(incomplete_block_moves(&journal_dir).unwrap().is_empty());
    }

    #[test]
    fn extract_preserves_bom_crlf_and_unicode_with_an_empty_skeleton() {
        let vault_dir = tempfile::tempdir().unwrap();
        let local_dir = tempfile::tempdir().unwrap();
        let source_text = "\u{feff}## Café 🧩\r\n\r\n### 子 😀\r\n\r\nRésumé text.\r\n";
        fs::write(vault_dir.path().join("Source.md"), source_text).unwrap();
        let vault = Vault::open(vault_dir.path()).unwrap();
        let catalog = Catalog::open(
            vault_dir.path(),
            &local_dir.path().join("catalog-device.json"),
        )
        .unwrap();
        let source_file = vault.read_note("Source.md").unwrap();
        let analysis = analyze(source_text);
        let fingerprints = crate::metadata::block_fingerprints("Source.md", source_text, &analysis);
        let ordinal = analysis
            .blocks
            .iter()
            .position(|block| block.heading_path.as_deref() == Some("Café 🧩"))
            .unwrap();
        let source_id = catalog.mint_identity(&fingerprints[ordinal]).unwrap();
        let (mut index, _) =
            crate::index::Index::open(&local_dir.path().join("index.sqlite")).unwrap();
        index.sync_with_catalog(&vault, &catalog).unwrap();
        let reader = index.reader().unwrap();
        let journal_dir = local_dir.path().join("move-journals");

        let plan = plan_block_extract(
            &vault,
            &catalog,
            &reader,
            BlockExtractRequest {
                source: BlockRef {
                    note: "Source.md".into(),
                    block_id: source_id,
                },
                destination: "Extracted.md".into(),
                title: "Café 🧩".into(),
                skeleton: String::new(),
                expected_source: source_file.revision,
            },
        )
        .unwrap();

        let report = commit_block_extract(&vault, &catalog, &journal_dir, plan).unwrap();

        assert_eq!(report.state, BlockMoveState::Completed);
        let source_after = fs::read(vault.root().join("Source.md")).unwrap();
        let destination_after = fs::read_to_string(vault.root().join("Extracted.md")).unwrap();
        assert!(source_after.starts_with(b"\xef\xbb\xbf"));
        assert!(
            String::from_utf8(source_after)
                .unwrap()
                .contains("## Café 🧩\r\n\r\n![[Café 🧩]]")
        );
        assert!(destination_after.starts_with("# Café 🧩\r\n^"));
        assert!(destination_after.contains("## 子 😀\r\n\r\nRésumé text."));
    }

    #[test]
    fn extract_refuses_missing_or_evicted_sources_without_writing() {
        let missing = fixture(false);
        fs::remove_file(missing.vault.root().join("Source.md")).unwrap();
        let reader = missing.index.reader().unwrap();
        let error = plan_block_extract(
            &missing.vault,
            &missing.catalog,
            &reader,
            BlockExtractRequest {
                source: missing.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: String::new(),
                expected_source: missing.source_revision.clone(),
            },
        )
        .unwrap_err();
        assert_eq!(error.code(), "not_found");
        assert!(!missing.vault.root().join("Extracted.md").exists());
        assert!(
            incomplete_block_moves(&missing.journal_dir)
                .unwrap()
                .is_empty()
        );

        let mut evicted = fixture(false);
        evicted.vault.mark_unavailable_for_test("Source.md");
        fs::remove_file(evicted.vault.root().join("Source.md")).unwrap();
        let reader = evicted.index.reader().unwrap();
        let error = plan_block_extract(
            &evicted.vault,
            &evicted.catalog,
            &reader,
            BlockExtractRequest {
                source: evicted.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: String::new(),
                expected_source: evicted.source_revision.clone(),
            },
        )
        .unwrap_err();
        assert_eq!(error.code(), "file_unavailable");
        assert!(!evicted.vault.root().join("Extracted.md").exists());
        assert!(
            incomplete_block_moves(&evicted.journal_dir)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn extract_refuses_an_empty_source_note_without_writing() {
        let mut fixture = fixture(false);
        fs::write(fixture.vault.root().join("Source.md"), "").unwrap();
        let source_revision = fixture.vault.read_note("Source.md").unwrap().revision;
        fixture
            .index
            .sync_with_catalog(&fixture.vault, &fixture.catalog)
            .unwrap();
        let reader = fixture.index.reader().unwrap();

        let error = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: String::new(),
                expected_source: source_revision,
            },
        )
        .unwrap_err();

        assert_eq!(error.code(), "block_gone");
        assert_eq!(
            fs::read(fixture.vault.root().join("Source.md")).unwrap(),
            b""
        );
        assert!(!fixture.vault.root().join("Extracted.md").exists());
        assert!(
            incomplete_block_moves(&fixture.journal_dir)
                .unwrap()
                .is_empty()
        );
    }

    #[cfg(unix)]
    #[test]
    fn extract_refuses_an_unreadable_referrer_without_writing() {
        let fixture = fixture(true);
        let referrer = fixture.vault.root().join("Referrer.md");
        fs::remove_file(&referrer).unwrap();
        fs::create_dir(&referrer).unwrap();
        let reader = fixture.index.reader().unwrap();

        let error = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: String::new(),
                expected_source: fixture.source_revision.clone(),
            },
        )
        .unwrap_err();

        assert_eq!(error.code(), "io");
        assert!(!fixture.vault.root().join("Extracted.md").exists());
        assert!(
            incomplete_block_moves(&fixture.journal_dir)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn extract_commit_rejects_stale_source_and_referrer_revisions() {
        let source_stale = fixture(false);
        let reader = source_stale.index.reader().unwrap();
        let plan = plan_block_extract(
            &source_stale.vault,
            &source_stale.catalog,
            &reader,
            BlockExtractRequest {
                source: source_stale.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: String::new(),
                expected_source: source_stale.source_revision.clone(),
            },
        )
        .unwrap();
        let source_path = source_stale.vault.root().join("Source.md");
        fs::write(&source_path, "external edit\n").unwrap();
        let error = commit_block_extract(
            &source_stale.vault,
            &source_stale.catalog,
            &source_stale.journal_dir,
            plan,
        )
        .unwrap_err();
        assert_eq!(error.code(), "stale_plan");
        assert_eq!(fs::read_to_string(source_path).unwrap(), "external edit\n");
        assert!(!source_stale.vault.root().join("Extracted.md").exists());
        assert!(
            incomplete_block_moves(&source_stale.journal_dir)
                .unwrap()
                .is_empty()
        );

        let referrer_stale = fixture(true);
        let reader = referrer_stale.index.reader().unwrap();
        let plan = plan_block_extract(
            &referrer_stale.vault,
            &referrer_stale.catalog,
            &reader,
            BlockExtractRequest {
                source: referrer_stale.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: String::new(),
                expected_source: referrer_stale.source_revision.clone(),
            },
        )
        .unwrap();
        assert!(
            plan.summary
                .referrers
                .iter()
                .any(|referrer| referrer.note == "Referrer.md")
        );
        let referrer_path = referrer_stale.vault.root().join("Referrer.md");
        fs::write(&referrer_path, "external edit\n").unwrap();
        let error = commit_block_extract(
            &referrer_stale.vault,
            &referrer_stale.catalog,
            &referrer_stale.journal_dir,
            plan,
        )
        .unwrap_err();
        assert_eq!(error.code(), "stale_plan");
        assert_eq!(
            fs::read_to_string(referrer_path).unwrap(),
            "external edit\n"
        );
        assert!(!referrer_stale.vault.root().join("Extracted.md").exists());
        assert!(
            incomplete_block_moves(&referrer_stale.journal_dir)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn concurrent_extractions_to_the_same_destination_do_not_overwrite_or_lose_content() {
        let mut fixture = fixture(false);
        let reader = fixture.index.reader().unwrap();
        let make_plan = || {
            plan_block_extract(
                &fixture.vault,
                &fixture.catalog,
                &reader,
                BlockExtractRequest {
                    source: fixture.source.clone(),
                    destination: "Extracted.md".into(),
                    title: "Extracted".into(),
                    skeleton: String::new(),
                    expected_source: fixture.source_revision.clone(),
                },
            )
            .unwrap()
        };
        let first_plan = make_plan();
        let second_plan = make_plan();
        assert_eq!(
            first_plan.journal.source_after_refs_hash,
            second_plan.journal.source_after_refs_hash
        );
        assert_eq!(
            first_plan.journal.source_after_remove_hash,
            second_plan.journal.source_after_remove_hash
        );
        assert_eq!(
            first_plan.journal.destination_after_hash,
            second_plan.journal.destination_after_hash
        );
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let (first, second) = std::thread::scope(|scope| {
            let first_barrier = barrier.clone();
            let first_vault = &fixture.vault;
            let first_catalog = &fixture.catalog;
            let first_journal_dir = &fixture.journal_dir;
            let first = scope.spawn(move || {
                first_barrier.wait();
                commit_block_extract(first_vault, first_catalog, first_journal_dir, first_plan)
            });
            let second_barrier = barrier.clone();
            let second_vault = &fixture.vault;
            let second_catalog = &fixture.catalog;
            let second_journal_dir = &fixture.journal_dir;
            let second = scope.spawn(move || {
                second_barrier.wait();
                commit_block_extract(
                    second_vault,
                    second_catalog,
                    second_journal_dir,
                    second_plan,
                )
            });
            (first.join().unwrap(), second.join().unwrap())
        });

        assert!(first.is_ok() || second.is_ok());
        for result in [&first, &second] {
            match result {
                Ok(_) => {}
                Err(error) => assert!(matches!(
                    error,
                    Error::StalePlan(_) | Error::AlreadyExists(_)
                )),
            }
        }
        let destination_after =
            fs::read_to_string(fixture.vault.root().join("Extracted.md")).unwrap();
        assert!(destination_after.contains("Moved text"));
        fixture
            .index
            .sync_with_catalog(&fixture.vault, &fixture.catalog)
            .unwrap();
        let reader = fixture.index.reader().unwrap();
        let recovered = recover_block_moves(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            &fixture.journal_dir,
        )
        .unwrap();
        for report in &recovered {
            assert_eq!(report.state, BlockMoveState::Completed, "{report:#?}");
            if report.sweep_pending {
                let sweep = sweep_block_move(
                    &fixture.vault,
                    &reader,
                    &fixture.journal_dir,
                    &report.move_id,
                )
                .unwrap();
                assert!(!sweep.sweep_pending);
            }
        }
        let source_after = fs::read_to_string(fixture.vault.root().join("Source.md")).unwrap();
        assert!(source_after.contains("![[Extracted]]"));
        let incomplete = incomplete_block_moves(&fixture.journal_dir).unwrap();
        assert!(
            incomplete.is_empty(),
            "{incomplete:#?}; {first:?}; {second:?}"
        );
    }

    #[test]
    fn extract_does_not_overwrite_a_destination_created_after_planning() {
        let fixture = fixture(false);
        let reader = fixture.index.reader().unwrap();
        let plan = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: "# Extracted\n\n".into(),
                expected_source: fixture.source_revision.clone(),
            },
        )
        .unwrap();
        let source_path = fixture.vault.root().join("Source.md");
        let source_before = fs::read(&source_path).unwrap();
        let destination_path = fixture.vault.root().join("Extracted.md");
        fs::write(&destination_path, "written by another process\n").unwrap();

        let error =
            commit_block_extract(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan)
                .unwrap_err();

        assert_eq!(error.code(), "already_exists");
        assert_eq!(
            fs::read(&destination_path).unwrap(),
            b"written by another process\n"
        );
        assert_eq!(fs::read(&source_path).unwrap(), source_before);
        assert!(
            incomplete_block_moves(&fixture.journal_dir)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn extract_refuses_to_plan_against_a_stale_source_index() {
        let fixture = fixture(false);
        let source_path = fixture.vault.root().join("Source.md");
        let indexed_revision = fixture.vault.read_note("Source.md").unwrap().revision;
        let mut source_text = fs::read_to_string(&source_path).unwrap();
        source_text.push_str("\nFresh text.\n");
        fs::write(&source_path, source_text).unwrap();
        let source_revision = fixture.vault.read_note("Source.md").unwrap().revision;
        let reader = fixture.index.reader().unwrap();

        let stale_source = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: "# Extracted\n\n".into(),
                expected_source: indexed_revision,
            },
        )
        .unwrap_err();
        assert_eq!(stale_source.code(), "stale_plan");

        let stale_index = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: "# Extracted\n\n".into(),
                expected_source: source_revision,
            },
        )
        .unwrap_err();

        assert_eq!(stale_index.code(), "stale_plan");
    }

    #[test]
    fn extract_recovery_rolls_forward_after_the_create_only_commit_point() {
        let fixture = fixture(false);
        let reader = fixture.index.reader().unwrap();
        let plan = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: "# Extracted\n\n".into(),
                expected_source: fixture.source_revision.clone(),
            },
        )
        .unwrap();
        let journal = plan.journal;
        save_journal(&fixture.journal_dir, &journal).unwrap();
        assert!(
            create_note_if_absent(
                fixture.vault.root(),
                &journal.destination,
                &journal.destination_after,
            )
            .unwrap()
        );
        assert!(!journal.destination_written);

        let reports = recover_block_moves(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            &fixture.journal_dir,
        )
        .unwrap();

        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].state, BlockMoveState::Completed);
        assert!(!reports[0].catalog_pending);
        assert!(
            fs::read_to_string(fixture.vault.root().join("Extracted.md"))
                .unwrap()
                .contains("Moved text")
        );
        assert!(
            fs::read_to_string(fixture.vault.root().join("Source.md"))
                .unwrap()
                .contains("![[Extracted]]")
        );
    }

    #[cfg(unix)]
    #[test]
    fn extract_recovery_refuses_destination_symlink_swapped_after_check_and_keeps_source() {
        use std::os::unix::fs::symlink;

        let fixture = fixture(false);
        let reader = fixture.index.reader().unwrap();
        let plan = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: "# Extracted\n\n".into(),
                expected_source: fixture.source_revision.clone(),
            },
        )
        .unwrap();
        let journal = plan.journal;
        save_journal(&fixture.journal_dir, &journal).unwrap();

        let source_path = fixture.vault.root().join(&journal.source);
        let source_before = fs::read(&source_path).unwrap();
        let destination_path = fixture.vault.root().join(&journal.destination);
        fs::write(&destination_path, &journal.destination_after).unwrap();
        let outside = tempfile::tempdir().unwrap();
        let matching_file = outside.path().join("Entry.md");
        fs::write(&matching_file, &journal.destination_after).unwrap();

        let error = create_only_hash_after_check(
            fixture.vault.root(),
            &journal.destination,
            journal.destination_after.len(),
            || {
                fs::remove_file(&destination_path).unwrap();
                symlink(&matching_file, &destination_path).unwrap();
            },
        )
        .unwrap_err();

        assert_eq!(error.code(), "io");
        assert_eq!(fs::read(&source_path).unwrap(), source_before);

        let reports = recover_block_moves(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            &fixture.journal_dir,
        )
        .unwrap();

        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].state, BlockMoveState::Incomplete);
        assert_eq!(fs::read(&source_path).unwrap(), source_before);
        assert!(
            fs::symlink_metadata(destination_path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[cfg(unix)]
    #[test]
    fn extract_recovery_refuses_destination_parent_symlink_swapped_after_check_and_keeps_source() {
        use std::os::unix::fs::symlink;

        let fixture = fixture(false);
        let reader = fixture.index.reader().unwrap();
        let plan = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Nested/Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: "# Extracted\n\n".into(),
                expected_source: fixture.source_revision.clone(),
            },
        )
        .unwrap();
        let journal = plan.journal;
        save_journal(&fixture.journal_dir, &journal).unwrap();

        let source_path = fixture.vault.root().join(&journal.source);
        let source_before = fs::read(&source_path).unwrap();
        let destination_path = fixture.vault.root().join(&journal.destination);
        let parent_path = destination_path.parent().unwrap();
        fs::create_dir(parent_path).unwrap();
        fs::write(
            &destination_path,
            vec![b'x'; journal.destination_after.len()],
        )
        .unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(
            outside.path().join("Extracted.md"),
            &journal.destination_after,
        )
        .unwrap();

        let error = create_only_hash_after_check(
            fixture.vault.root(),
            &journal.destination,
            journal.destination_after.len(),
            || {
                fs::rename(parent_path, fixture.vault.root().join("Retained")).unwrap();
                symlink(outside.path(), parent_path).unwrap();
            },
        )
        .unwrap_err();

        assert_eq!(error.code(), "invalid_path");
        assert_eq!(fs::read(&source_path).unwrap(), source_before);

        let reports = recover_block_moves(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            &fixture.journal_dir,
        )
        .unwrap();

        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].state, BlockMoveState::Incomplete);
        assert_eq!(fs::read(&source_path).unwrap(), source_before);
        assert!(
            fs::symlink_metadata(parent_path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read(outside.path().join("Extracted.md")).unwrap(),
            journal.destination_after.as_bytes()
        );
    }

    #[test]
    fn extract_recovery_preserves_post_commit_destination_edits() {
        let fixture = fixture(false);
        let reader = fixture.index.reader().unwrap();
        let plan = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: "# Extracted\n\n".into(),
                expected_source: fixture.source_revision.clone(),
            },
        )
        .unwrap();
        let mut journal = plan.journal;
        journal.destination_written = true;
        journal.source_refs_written = true;
        save_journal(&fixture.journal_dir, &journal).unwrap();

        fs::write(
            fixture.vault.root().join(&journal.source),
            &journal.source_after_refs,
        )
        .unwrap();
        assert!(journal.source_after_refs.contains("[[Extracted#^block-a]]"));
        assert!(journal.source_after_refs.contains("Moved text"));
        let external_destination = format!("{}\nExternal edit.\n", journal.destination_after);
        fs::write(
            fixture.vault.root().join(&journal.destination),
            &external_destination,
        )
        .unwrap();
        assert!(destination_has_anchor(fixture.vault.root(), &journal));

        let reports = recover_block_moves(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            &fixture.journal_dir,
        )
        .unwrap();

        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].state, BlockMoveState::Incomplete);
        assert_eq!(
            fs::read_to_string(fixture.vault.root().join(&journal.destination)).unwrap(),
            external_destination
        );
        let source_after = fs::read_to_string(fixture.vault.root().join(&journal.source)).unwrap();
        assert!(source_after.contains("[[Extracted#^block-a]]"));
        assert!(source_after.contains("Moved text"));
        assert!(!source_after.contains("![[Extracted]]"));
        let incomplete = incomplete_block_moves(&fixture.journal_dir).unwrap();
        assert_eq!(incomplete.len(), 1);
        assert!(
            incomplete[0]
                .reason
                .contains("destination changed after extraction commit")
        );
        assert!(incomplete[0].pending_notes.contains(&journal.source));

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let destination = fixture.vault.root().join(&journal.destination);
            fs::remove_file(&destination).unwrap();
            symlink(fixture.vault.root().join(&journal.source), &destination).unwrap();

            let reports = recover_block_moves(
                &fixture.vault,
                &fixture.catalog,
                &reader,
                &fixture.journal_dir,
            )
            .unwrap();

            assert_eq!(reports.len(), 1);
            assert_eq!(reports[0].state, BlockMoveState::Incomplete);
            assert!(
                fs::symlink_metadata(destination)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(
                incomplete_block_moves(&fixture.journal_dir).unwrap().len(),
                1
            );
        }
    }

    #[test]
    fn extract_creates_missing_destination_folders_and_refuses_symlinks() {
        let fixture = fixture(false);
        let reader = fixture.index.reader().unwrap();
        for destination in ["Nested/../Extracted.md", "bad:stream.md", "CON.md"] {
            let invalid = plan_block_extract(
                &fixture.vault,
                &fixture.catalog,
                &reader,
                BlockExtractRequest {
                    source: fixture.source.clone(),
                    destination: destination.into(),
                    title: "Extracted".into(),
                    skeleton: "# Extracted\n\n".into(),
                    expected_source: fixture.source_revision.clone(),
                },
            )
            .unwrap_err();
            assert_eq!(invalid.code(), "invalid_path", "{destination}");
        }
        let missing = plan_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &reader,
            BlockExtractRequest {
                source: fixture.source.clone(),
                destination: "Missing/Extracted.md".into(),
                title: "Extracted".into(),
                skeleton: "# Extracted\n\n".into(),
                expected_source: fixture.source_revision.clone(),
            },
        )
        .unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = tempfile::tempdir().unwrap();
            symlink(outside.path(), fixture.vault.root().join("Linked")).unwrap();
            let linked = plan_block_extract(
                &fixture.vault,
                &fixture.catalog,
                &reader,
                BlockExtractRequest {
                    source: fixture.source.clone(),
                    destination: "Linked/Extracted.md".into(),
                    title: "Extracted".into(),
                    skeleton: "# Extracted\n\n".into(),
                    expected_source: fixture.source_revision.clone(),
                },
            )
            .unwrap_err();
            assert_eq!(linked.code(), "invalid_path");
        }
        let report = commit_block_extract(
            &fixture.vault,
            &fixture.catalog,
            &fixture.journal_dir,
            missing,
        )
        .unwrap();
        assert_eq!(report.state, BlockMoveState::Completed);
        assert!(fixture.vault.root().join("Missing/Extracted.md").is_file());
    }

    #[test]
    fn extract_destination_create_only_write_is_atomic_between_competitors() {
        let root = tempfile::tempdir().unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let workers = ["Alpha\n", "Bravo\n"].map(|content| {
            let root = root.path().to_path_buf();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                create_note_if_absent(&root, "New/Entry.md", content).unwrap()
            })
        });
        barrier.wait();
        let results = workers.map(|worker| worker.join().unwrap());

        assert_eq!(results.into_iter().filter(|created| *created).count(), 1);
        let written = fs::read_to_string(root.path().join("New/Entry.md")).unwrap();
        assert!(matches!(written.as_str(), "Alpha\n" | "Bravo\n"));
    }

    #[cfg(unix)]
    #[test]
    fn extract_create_only_link_uses_validated_parent_handle_after_symlink_swap() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let destination = "Nested/Entry.md";
        create_parent_directories(root.path(), destination).unwrap();
        let parent = root.path().join("Nested");
        let parent_handle = open_note_parent(root.path(), destination).unwrap();
        let temporary_name = std::ffi::OsStr::new(".extract.tmp");
        let temporary = parent.join(temporary_name);
        let mut temporary_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .unwrap();
        temporary_file.write_all(b"entry\n").unwrap();

        fs::rename(&parent, root.path().join("Retained")).unwrap();
        symlink(outside.path(), &parent).unwrap();

        let error = link_note_if_absent(
            &parent_handle,
            root.path(),
            destination,
            temporary_name,
            &temporary_file,
        )
        .unwrap_err();

        assert_eq!(error.code(), "invalid_path");
        assert!(!outside.path().join("Entry.md").exists());
        assert!(!root.path().join("Retained/Entry.md").exists());
        assert!(root.path().join("Retained/.extract.tmp").exists());
    }

    #[test]
    fn move_rewrites_in_vault_links_and_transitions_block_identity() {
        let mut fixture = fixture(true);
        let plan = fixture
            .plan(
                &fixture.source,
                destination(),
                &fixture.source_revision,
                &fixture.destination_revision,
            )
            .unwrap();
        assert!(
            plan.summary
                .referrers
                .iter()
                .any(|referrer| referrer.note == "Referrer.md")
        );
        let anchor = plan.summary.anchor.clone();
        let report =
            commit_block_move(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan)
                .unwrap();
        assert_eq!(report.state, BlockMoveState::Completed);
        assert!(report.sweep_pending);
        assert!(!report.catalog_pending);
        assert_eq!(report.anchor, "block-a");
        for note in &report.rewritten_notes {
            let on_disk = fs::read(fixture.vault.root().join(note)).unwrap();
            assert_eq!(
                report.written_hashes.get(note),
                Some(&blake3::hash(&on_disk).to_hex().to_string()),
                "{note}: the report names the hash the move wrote"
            );
        }

        let source = fs::read_to_string(fixture.vault.root().join("Source.md")).unwrap();
        let destination = fs::read_to_string(fixture.vault.root().join("Destination.md")).unwrap();
        let referrer = fs::read_to_string(fixture.vault.root().join("Referrer.md")).unwrap();
        assert!(!source.contains("Moved text"));
        assert!(source.contains("[[Destination#^block-a]]"));
        assert!(destination.contains("Moved text with [[Destination#^block-a]] ^block-a"));
        assert!(destination.contains("[[Destination#^block-a|old]]"));
        assert!(referrer.contains("[[Destination#^block-a|alias]]"));
        assert!(referrer.contains("![[Destination#^block-a]]"));

        let destination_text =
            fs::read_to_string(fixture.vault.root().join("Destination.md")).unwrap();
        let analysis = analyze(&destination_text);
        let fingerprints =
            crate::metadata::block_fingerprints("Destination.md", &destination_text, &analysis);
        let ordinal = analysis
            .blocks
            .iter()
            .position(|block| block.anchor.as_deref() == Some(anchor.as_str()))
            .unwrap();
        let moved_id = fixture
            .catalog
            .identity_for(&fingerprints[ordinal])
            .unwrap()
            .unwrap();
        assert_eq!(
            fixture.catalog.resolve_identity(&moved_id).unwrap(),
            fixture
                .catalog
                .resolve_identity(&fixture.source.block_id)
                .unwrap()
        );
        let fresh_vault = Vault::open(fixture.vault.root()).unwrap();
        fixture
            .index
            .sync_with_catalog(&fresh_vault, &fixture.catalog)
            .unwrap();
        let reader = fixture.index.reader().unwrap();
        let report =
            sweep_block_move(&fresh_vault, &reader, &fixture.journal_dir, &report.move_id).unwrap();
        assert!(!report.sweep_pending);
        assert!(
            incomplete_block_moves(&fixture.journal_dir)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn move_makes_generated_block_portable_with_deterministic_anchor() {
        let mut fixture = fixture(false);
        let source_path = fixture.vault.root().join("Source.md");
        fs::write(&source_path, "Before.\n\nMoved text with café.\n").unwrap();
        let vault = Vault::open(fixture.vault.root()).unwrap();
        let source_file = vault.read_note("Source.md").unwrap();
        let source_text = source_file.text().unwrap();
        let analysis = analyze(source_text);
        let fingerprints = crate::metadata::block_fingerprints("Source.md", source_text, &analysis);
        let ordinal = analysis
            .blocks
            .iter()
            .position(|block| {
                block.kind == "paragraph"
                    && source_text[block.byte_start as usize..block.byte_end as usize]
                        .contains("café")
            })
            .unwrap();
        let id = fixture
            .catalog
            .mint_identity(&fingerprints[ordinal])
            .unwrap();
        fixture
            .index
            .sync_with_catalog(&vault, &fixture.catalog)
            .unwrap();
        let source = BlockRef {
            note: "Source.md".into(),
            block_id: id.clone(),
        };
        let plan = fixture
            .plan(
                &source,
                destination(),
                &source_file.revision,
                &fixture.destination_revision,
            )
            .unwrap();
        assert!(plan.summary.will_make_portable);
        let anchor = plan.summary.anchor.clone();
        assert_eq!(anchor.len(), 8);
        assert!(
            anchor
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ('2'..='7').contains(&ch))
        );
        let report =
            commit_block_move(&vault, &fixture.catalog, &fixture.journal_dir, plan).unwrap();
        assert_eq!(report.state, BlockMoveState::Completed);
        let moved = fs::read_to_string(fixture.vault.root().join("Destination.md")).unwrap();
        assert!(moved.contains(&format!("Moved text with café. ^{anchor}")));
        assert!(
            !fs::read_to_string(source_path)
                .unwrap()
                .contains("Moved text")
        );
    }

    #[test]
    fn stale_referrer_rejects_move_before_destination_commit() {
        let fixture = fixture(true);
        let plan = fixture
            .plan(
                &fixture.source,
                destination(),
                &fixture.source_revision,
                &fixture.destination_revision,
            )
            .unwrap();
        fs::write(
            fixture.vault.root().join("Referrer.md"),
            "Changed after planning.\n",
        )
        .unwrap();
        let refused =
            commit_block_move(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan)
                .unwrap_err();
        assert_eq!(refused.code(), "stale_plan");
        assert_eq!(
            fs::read_to_string(fixture.vault.root().join("Destination.md")).unwrap(),
            "Destination note.\n\nSee [[Source#^block-a|old]].\n"
        );
        assert!(
            fs::read_to_string(fixture.vault.root().join("Source.md"))
                .unwrap()
                .contains("Moved text")
        );
        assert!(
            incomplete_block_moves(&fixture.journal_dir)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn planning_refusals_have_codes_the_ui_can_act_on() {
        let fixture = fixture(false);
        let stale = Revision {
            hash: "not-the-current-hash".into(),
            ..fixture.source_revision.clone()
        };
        let error = fixture
            .plan(
                &fixture.source,
                destination(),
                &stale,
                &fixture.destination_revision,
            )
            .unwrap_err();
        assert_eq!(error.code(), "stale_plan");

        let gone = BlockRef {
            note: "Source.md".into(),
            block_id: "no-such-block".into(),
        };
        let error = fixture
            .plan(
                &gone,
                destination(),
                &fixture.source_revision,
                &fixture.destination_revision,
            )
            .unwrap_err();
        assert_eq!(error.code(), "block_gone");
    }

    #[test]
    fn catalog_warning_does_not_turn_a_finished_markdown_move_incomplete() {
        let fixture = fixture(false);
        let plan = fixture
            .plan(
                &fixture.source,
                destination(),
                &fixture.source_revision,
                &fixture.destination_revision,
            )
            .unwrap();
        let mut journal = plan.journal;
        journal.destination_written = true;
        journal.source_removed = true;
        journal.identity_transitioned = false;
        journal.identity_error = None;
        journal.sweep_pending = false;

        let report = report_for(&fixture.vault, &journal);
        assert_eq!(report.state, BlockMoveState::Completed);
        assert!(report.catalog_pending);
        assert!(report.identity_error.is_none());
        save_journal(&fixture.journal_dir, &journal).unwrap();
        let incomplete = incomplete_block_moves(&fixture.journal_dir).unwrap();
        assert_eq!(incomplete.len(), 1);
        assert_eq!(incomplete[0].move_id, journal.move_id);
        assert_eq!(incomplete[0].pending_notes, [journal.destination]);
        assert_eq!(
            incomplete[0].reason,
            "catalog identity transition is pending"
        );
    }

    #[test]
    fn a_moved_list_item_carries_its_anchor_on_its_own_line_not_its_childs() {
        let source = "- item\n  - nested\n- other\n";
        let analysis = analyze(source);
        let block = analysis
            .blocks
            .iter()
            .find(|block| block.kind == "list_item")
            .unwrap();
        let span = block_span(source, block, true).unwrap();
        assert_eq!(
            block_fragment(source, span, &analysis, block, "id", "\n").unwrap(),
            "- item ^id\n  - nested"
        );
    }

    #[test]
    fn notes_that_never_mention_the_anchor_are_not_parsed_for_links() {
        assert!(mentions_anchor("See [[Src#^Block-A]].", "block-a"));
        assert!(!mentions_anchor("See [[Src#^other]].", "block-a"));
        assert!(!mentions_anchor("anything", ""));
    }

    #[test]
    fn newly_created_referrer_is_rewritten_by_the_post_commit_sweep() {
        let mut fixture = fixture(false);
        let plan = fixture
            .plan(
                &fixture.source,
                destination(),
                &fixture.source_revision,
                &fixture.destination_revision,
            )
            .unwrap();
        fs::write(
            fixture.vault.root().join("NewReferrer.md"),
            "[[Source#^block-a]]\n",
        )
        .unwrap();
        let report =
            commit_block_move(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan)
                .unwrap();
        let fresh_vault = Vault::open(fixture.vault.root()).unwrap();
        fixture
            .index
            .sync_with_catalog(&fresh_vault, &fixture.catalog)
            .unwrap();
        let reader = fixture.index.reader().unwrap();
        let mut report =
            sweep_block_move(&fresh_vault, &reader, &fixture.journal_dir, &report.move_id).unwrap();
        assert_eq!(report.state, BlockMoveState::Completed);
        assert!(report.sweep_pending);
        assert!(
            fs::read_to_string(fixture.vault.root().join("NewReferrer.md"))
                .unwrap()
                .contains("[[Destination#^block-a]]")
        );
        let indexed_vault = Vault::open(fixture.vault.root()).unwrap();
        fixture
            .index
            .sync_with_catalog(&indexed_vault, &fixture.catalog)
            .unwrap();
        let indexed_reader = fixture.index.reader().unwrap();
        report = sweep_block_move(
            &indexed_vault,
            &indexed_reader,
            &fixture.journal_dir,
            &report.move_id,
        )
        .unwrap();
        assert!(!report.sweep_pending);
        assert!(
            incomplete_block_moves(&fixture.journal_dir)
                .unwrap()
                .is_empty()
        );
    }

    /// A journal whose destination write happened and nothing after it did.
    fn committed_destination(fixture: &Fixture) -> MoveJournal {
        let mut journal = fixture
            .plan(
                &fixture.source,
                destination(),
                &fixture.source_revision,
                &fixture.destination_revision,
            )
            .unwrap()
            .journal;
        fs::write(
            fixture.vault.root().join("Destination.md"),
            &journal.destination_after,
        )
        .unwrap();
        journal.destination_written = true;
        save_journal(&fixture.journal_dir, &journal).unwrap();
        journal
    }

    fn recover(fixture: &Fixture) -> Vec<BlockMoveReport> {
        let vault = Vault::open(fixture.vault.root()).unwrap();
        let reader = fixture.index.reader().unwrap();
        recover_block_moves(&vault, &fixture.catalog, &reader, &fixture.journal_dir).unwrap()
    }

    fn finish(fixture: &Fixture, id: &str, confirmed: &[(&str, &str)]) -> BlockMoveFinish {
        let vault = Vault::open(fixture.vault.root()).unwrap();
        let reader = fixture.index.reader().unwrap();
        let confirmed = confirmed
            .iter()
            .map(|(note, hash)| (note.to_string(), hash.to_string()))
            .collect();
        finish_block_move_with_save_lock(
            &vault,
            &reader,
            &fixture.catalog,
            &fixture.journal_dir,
            id,
            &confirmed,
            None,
        )
        .unwrap()
    }

    fn note(fixture: &Fixture, name: &str) -> String {
        fs::read_to_string(fixture.vault.root().join(name)).unwrap()
    }

    #[test]
    fn dismiss_before_the_commit_point_drops_only_the_journal() {
        let fixture = fixture(true);
        let journal = fixture
            .plan(
                &fixture.source,
                destination(),
                &fixture.source_revision,
                &fixture.destination_revision,
            )
            .unwrap()
            .journal;
        save_journal(&fixture.journal_dir, &journal).unwrap();
        let before = ["Source.md", "Destination.md", "Referrer.md"].map(|n| note(&fixture, n));

        dismiss_block_move(
            &fixture.vault,
            &fixture.catalog,
            &fixture.journal_dir,
            &journal.move_id,
        )
        .unwrap();

        assert!(
            incomplete_block_moves(&fixture.journal_dir)
                .unwrap()
                .is_empty()
        );
        let after = ["Source.md", "Destination.md", "Referrer.md"].map(|n| note(&fixture, n));
        assert_eq!(after, before);
        assert_eq!(
            fixture
                .catalog
                .identity_for(&journal.source_fingerprint)
                .unwrap()
                .as_deref(),
            Some(fixture.source.block_id.as_str())
        );
    }

    #[test]
    fn dismiss_after_the_commit_point_keeps_both_copies_and_moves_the_identity() {
        let mut fixture = fixture(true);
        let journal = committed_destination(&fixture);
        // The destination copy was indexed on its own before the person dismissed the move.
        let vault = Vault::open(fixture.vault.root()).unwrap();
        fixture
            .index
            .sync_with_catalog(&vault, &fixture.catalog)
            .unwrap();
        let before = ["Source.md", "Destination.md", "Referrer.md"].map(|n| note(&fixture, n));
        // Harder still: something minted the destination copy its own identity meanwhile.
        let moved = moved_fingerprints(vault.root(), &journal).unwrap();
        fixture.catalog.mint_identity(&moved[0].2).unwrap();

        dismiss_block_move(
            &vault,
            &fixture.catalog,
            &fixture.journal_dir,
            &journal.move_id,
        )
        .unwrap();

        let after = ["Source.md", "Destination.md", "Referrer.md"].map(|n| note(&fixture, n));
        assert_eq!(after, before, "no text is written or deleted");
        assert!(recover(&fixture).is_empty(), "the journal is gone");
        let id = fixture.source.block_id.as_str();
        assert_ne!(
            fixture
                .catalog
                .identity_for(&journal.source_fingerprint)
                .unwrap()
                .as_deref(),
            Some(id),
            "the source copy no longer holds the moved identity"
        );
        fixture
            .index
            .sync_with_catalog(&vault, &fixture.catalog)
            .unwrap();
        let location = fixture
            .index
            .reader()
            .unwrap()
            .block_location(id)
            .unwrap()
            .unwrap();
        assert_eq!(location.path, "Destination.md");
    }

    #[test]
    fn finish_writes_nothing_until_a_changed_revision_is_confirmed() {
        let fixture = fixture(true);
        let journal = committed_destination(&fixture);
        let edited = "Edited since. [[Source#^block-a|alias]]\n";
        fs::write(fixture.vault.root().join("Referrer.md"), edited).unwrap();
        let source = note(&fixture, "Source.md");

        let BlockMoveFinish::Changed { notes } = finish(&fixture, &journal.move_id, &[]) else {
            panic!("a changed referrer must be confirmed");
        };
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].note, "Referrer.md");
        assert_eq!(note(&fixture, "Source.md"), source);
        assert_eq!(note(&fixture, "Referrer.md"), edited);
        // A confirmation of some other revision does not count.
        assert!(matches!(
            finish(&fixture, &journal.move_id, &[("Referrer.md", "stale")]),
            BlockMoveFinish::Changed { .. }
        ));

        let BlockMoveFinish::Finished { report } = finish(
            &fixture,
            &journal.move_id,
            &[("Referrer.md", &notes[0].hash)],
        ) else {
            panic!("the confirmed revision lets the move finish");
        };
        assert_eq!(report.state, BlockMoveState::Completed);
        assert!(!note(&fixture, "Source.md").contains("Moved text"));
        assert!(note(&fixture, "Referrer.md").contains("Destination"));
        assert!(note(&fixture, "Referrer.md").starts_with("Edited since."));
    }

    #[test]
    fn recovery_reports_an_unreadable_referrer_and_finishes_the_rest() {
        let fixture = fixture(true);
        committed_destination(&fixture);
        let referrer = fixture.vault.root().join("Referrer.md");
        fs::write(&referrer, b"[[Source#^block-a]] \xff\n").unwrap();

        let reports = recover(&fixture);
        assert_eq!(reports[0].state, BlockMoveState::Incomplete);
        assert_eq!(reports[0].pending_notes, ["Referrer.md"]);
        assert!(reports[0].skipped_referrers[0].reason.contains("UTF-8"));
        assert_eq!(fs::read(&referrer).unwrap(), b"[[Source#^block-a]] \xff\n");
        let source = fs::read_to_string(fixture.vault.root().join("Source.md")).unwrap();
        assert!(!source.contains("Moved text"));

        fs::write(&referrer, "[[Source#^block-a]]\n").unwrap();
        assert_eq!(recover(&fixture)[0].state, BlockMoveState::Completed);
        assert_eq!(
            fs::read_to_string(&referrer).unwrap(),
            "[[Destination#^block-a]]\n"
        );
    }

    #[test]
    fn recovery_keeps_the_journal_when_the_source_cannot_be_read() {
        let fixture = fixture(false);
        let journal = committed_destination(&fixture);
        let source = fixture.vault.root().join("Source.md");
        fs::write(&source, b"Moved text ^block-a \xff\n").unwrap();

        let reports = recover(&fixture);
        assert_eq!(reports[0].state, BlockMoveState::Incomplete);
        assert_eq!(fs::read(&source).unwrap(), b"Moved text ^block-a \xff\n");
        assert!(journal_path(&fixture.journal_dir, &journal.move_id).exists());
    }

    #[test]
    fn recovery_never_removes_a_block_edited_after_the_commit() {
        let fixture = fixture(false);
        committed_destination(&fixture);
        let source = fixture.vault.root().join("Source.md");
        let edited = "Before.\n\nMoved text, now longer ^block-a\n\nSee [[Source#^block-a]].\n";
        fs::write(&source, edited).unwrap();

        let reports = recover(&fixture);
        assert_eq!(reports[0].state, BlockMoveState::Incomplete);
        assert_eq!(fs::read_to_string(&source).unwrap(), edited);

        // Deleting the leftover block is how a person settles it.
        fs::write(&source, "Before.\n\nSee [[Source#^block-a]].\n").unwrap();
        assert_eq!(recover(&fixture)[0].state, BlockMoveState::Completed);
    }

    #[test]
    fn recovery_reports_an_edited_unanchored_block_instead_of_completing() {
        let mut fixture = fixture(false);
        let source = fixture.vault.root().join("Source.md");
        fs::write(&source, "Before.\n\nPlain text.\n").unwrap();
        fixture.vault = Vault::open(fixture.vault.root()).unwrap();
        let file = fixture.vault.read_note("Source.md").unwrap();
        let text = file.text().unwrap();
        let fingerprints = crate::metadata::block_fingerprints("Source.md", text, &analyze(text));
        fixture.source.block_id = fixture.catalog.mint_identity(&fingerprints[1]).unwrap();
        fixture.source_revision = file.revision;
        fixture
            .index
            .sync_with_catalog(&fixture.vault, &fixture.catalog)
            .unwrap();
        committed_destination(&fixture);
        let edited = "Before.\n\nPlain text, now longer.\n";
        fs::write(&source, edited).unwrap();

        let reports = recover(&fixture);
        assert_eq!(reports[0].state, BlockMoveState::Incomplete);
        assert_eq!(fs::read_to_string(&source).unwrap(), edited);

        fs::write(&source, "Before.\n").unwrap();
        assert_eq!(recover(&fixture)[0].state, BlockMoveState::Completed);
    }

    #[test]
    fn recovery_still_removes_an_untouched_block_after_edits_elsewhere() {
        let fixture = fixture(false);
        committed_destination(&fixture);
        let source = fixture.vault.root().join("Source.md");
        fs::write(
            &source,
            "Changed.\n\nMoved text with [[#^block-a]] ^block-a\n\nAdded.\n",
        )
        .unwrap();

        assert_eq!(recover(&fixture)[0].state, BlockMoveState::Completed);
        assert_eq!(fs::read_to_string(&source).unwrap(), "Changed.\n\nAdded.\n");
    }

    #[test]
    fn moving_a_block_takes_its_anchored_children_identities_and_links() {
        let mut fixture = fixture(false);
        let root = fixture.vault.root().to_path_buf();
        let text = "Before.\n\n- parent\n  - child ^child-a\n  - plain\n\nSee [[#^child-a]].\n";
        fs::write(root.join("Source.md"), text).unwrap();
        fs::write(root.join("Referrer.md"), "[[Source#^child-a]]\n").unwrap();
        fixture.vault = Vault::open(&root).unwrap();
        let analysis = analyze(text);
        let fingerprints = crate::metadata::block_fingerprints("Source.md", text, &analysis);
        let starting = |prefix: &str| {
            analysis
                .blocks
                .iter()
                .position(|block| {
                    block.kind == "list_item"
                        && text[block.byte_start as usize..].starts_with(prefix)
                })
                .unwrap()
        };
        let mint = |prefix| {
            fixture
                .catalog
                .mint_identity(&fingerprints[starting(prefix)])
                .unwrap()
        };
        let (parent, child, plain) = (mint("- parent"), mint("- child"), mint("- plain"));
        fixture.source.block_id = parent;
        fixture.source_revision = fixture.vault.read_note("Source.md").unwrap().revision;
        fixture
            .index
            .sync_with_catalog(&fixture.vault, &fixture.catalog)
            .unwrap();
        let plan = fixture
            .plan(
                &fixture.source,
                destination(),
                &fixture.source_revision,
                &fixture.destination_revision,
            )
            .unwrap();
        assert!(
            plan.summary
                .referrers
                .iter()
                .any(|referrer| referrer.note == "Referrer.md")
        );

        let report =
            commit_block_move(&fixture.vault, &fixture.catalog, &fixture.journal_dir, plan)
                .unwrap();
        assert_eq!(report.state, BlockMoveState::Completed);
        assert!(!report.catalog_pending);
        assert!(report.sweep_pending);
        assert_eq!(
            fs::read_to_string(root.join("Referrer.md")).unwrap(),
            "[[Destination#^child-a]]\n"
        );
        let source = fs::read_to_string(root.join("Source.md")).unwrap();
        assert!(source.contains("[[Destination#^child-a]]"), "{source}");

        let moved = fs::read_to_string(root.join("Destination.md")).unwrap();
        let analysis = analyze(&moved);
        let fingerprints = crate::metadata::block_fingerprints("Destination.md", &moved, &analysis);
        let ids = fixture
            .catalog
            .identities_or_provisional(&fingerprints)
            .unwrap();
        for (prefix, id) in [("- child", child), ("- plain", plain)] {
            let ordinal = analysis
                .blocks
                .iter()
                .position(|block| {
                    block.kind == "list_item"
                        && moved[block.byte_start as usize..].starts_with(prefix)
                })
                .unwrap();
            assert_eq!(
                fixture.catalog.resolve_identity(&ids[ordinal]).unwrap(),
                id,
                "{prefix}"
            );
        }
    }

    #[test]
    fn resume_replans_changed_referrer_after_destination_commit() {
        let mut fixture = fixture(true);
        let plan = fixture
            .plan(
                &fixture.source,
                destination(),
                &fixture.source_revision,
                &fixture.destination_revision,
            )
            .unwrap();
        let mut journal = plan.journal;
        fs::write(
            fixture.vault.root().join("Destination.md"),
            &journal.destination_after,
        )
        .unwrap();
        journal.destination_written = true;
        save_journal(&fixture.journal_dir, &journal).unwrap();
        fs::write(
            fixture.vault.root().join("Referrer.md"),
            "A newer paragraph.\n\n[[Source#^block-a|alias]]\n",
        )
        .unwrap();

        let fresh_vault = Vault::open(fixture.vault.root()).unwrap();
        fixture
            .index
            .sync_with_catalog(&fresh_vault, &fixture.catalog)
            .unwrap();
        let reader = fixture.index.reader().unwrap();

        let mut report = resume_block_move(
            &fresh_vault,
            &reader,
            &fixture.catalog,
            &fixture.journal_dir,
            &journal.move_id,
        )
        .unwrap();
        assert_eq!(report.state, BlockMoveState::Completed);
        assert!(report.sweep_pending);
        let referrer = fs::read_to_string(fixture.vault.root().join("Referrer.md")).unwrap();
        assert!(referrer.contains("A newer paragraph."));
        assert!(referrer.contains("[[Destination#^block-a|alias]]"));
        assert!(!referrer.contains("[[Source#^block-a"));
        let post_resume_vault = Vault::open(fixture.vault.root()).unwrap();
        fixture
            .index
            .sync_with_catalog(&post_resume_vault, &fixture.catalog)
            .unwrap();
        let post_resume_reader = fixture.index.reader().unwrap();
        report = sweep_block_move(
            &post_resume_vault,
            &post_resume_reader,
            &fixture.journal_dir,
            &journal.move_id,
        )
        .unwrap();
        assert!(!report.sweep_pending);
        assert!(
            !fixture
                .journal_dir
                .join(format!("{JOURNAL_PREFIX}{}.json", journal.move_id))
                .exists()
        );
    }
}
