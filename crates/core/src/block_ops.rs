//! Revision-checked block moves. Plans are dry runs; commit journals the destination,
//! referrer rewrites, and source removal so recovery can always roll forward.

use std::fs::{self, File};
use std::io::{self, Write};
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
    Some(format!(
        "{}{}#^{}{}",
        &raw[..url_start],
        destination,
        anchor,
        &raw[url_end..]
    ))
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
    let nested = descendants(&analysis, top);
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
    let destination_hash = disk_hash(root, &journal.destination);
    if !journal.destination_written {
        if destination_hash.as_deref() == Some(journal.destination_after_hash.as_str()) {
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
        } else if destination_has_anchor(root, journal) {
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
                    Ok(false) => {
                        journal.source_refs_skipped =
                            Some("source changed after the destination commit".into());
                    }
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
                    journal.referrers[index].skipped =
                        Some("referrer changed during the move".into());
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
                        journal.source_refs_skipped =
                            Some("source changed before block removal".into());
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
    let mut paths = indexed_referrers(reader, vault, &journal.source, &anchors)?
        .into_keys()
        .collect::<std::collections::BTreeSet<_>>();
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
        let patches = matching_link_patches(
            vault,
            &note,
            text,
            &journal.source,
            &journal.destination,
            &anchors,
            None,
        );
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
    if anchors.is_empty() {
        journal.sweep_pending = false;
        save_journal(journal_dir, &journal)?;
        return Ok(report_for(vault, &journal));
    }

    let mut notes = std::collections::BTreeSet::new();
    let indexed = match indexed_referrers(reader, vault, &journal.source, &anchors) {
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
    notes.extend(indexed.into_keys());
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
        let patches = matching_link_patches(
            vault,
            &note,
            text,
            &journal.source,
            &journal.destination,
            &anchors,
            None,
        );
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
            Err(Error::StalePlan(_)) => {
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
