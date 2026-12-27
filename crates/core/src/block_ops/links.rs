//! Finding the links that point at what moved, and rewriting them.

use std::ops::Range;

use crate::index::IndexReader;
use crate::link_source::link_parts;
use crate::markdown::{Block, LinkSpan, link_spans, percent_decode};
use crate::note::Revision;
use crate::source_offset::SourceOffsetMap;
use crate::vault::Vault;
use crate::{Error, Result};

use super::{ExtractedLinkContext, LinkPatch};

pub(super) fn primary_anchor(block: &Block) -> Option<&str> {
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

/// Every other indexed note that links to `source_note`, with its indexed hash. An extraction
/// re-reads this set at commit and refuses the plan when it differs.
pub(crate) fn indexed_note_referrer_set(
    reader: &IndexReader,
    vault: &Vault,
    source_note: &str,
) -> Result<std::collections::BTreeMap<String, String>> {
    let mut set = std::collections::BTreeMap::new();
    for backlink in reader.backlinks(vault, source_note)? {
        if backlink.source_path == source_note || set.contains_key(&backlink.source_path) {
            continue;
        }
        let indexed = reader
            .indexed_note_revision(&backlink.source_path)?
            .ok_or_else(|| {
                Error::StalePlan(format!(
                    "the index no longer has '{}'",
                    backlink.source_path
                ))
            })?;
        set.insert(backlink.source_path, indexed.hash);
    }
    Ok(set)
}

/// The path and fragment of a link that has a fragment, as written.
pub(super) fn raw_link_parts(raw: &str, span: &LinkSpan) -> Option<(String, String)> {
    let parts = link_parts(raw, span.wiki, &span.target)?;
    let path = &raw[parts.path];
    let path = if span.wiki { path.trim() } else { path };
    Some((path.to_string(), raw[parts.fragment?].to_string()))
}

/// The edit that points a link with a fragment at `destination`, and at `fragment` when one
/// is given. It covers only the path and fragment, so a link in another's label stays apart.
fn splice_link(
    raw: &str,
    span: &LinkSpan,
    destination: &str,
    fragment: Option<&str>,
) -> Option<LinkPatch> {
    let parts = link_parts(raw, span.wiki, &span.target)?;
    let old_fragment = parts.fragment?;
    let old_path = &raw[parts.path.clone()];
    let destination = if old_path.ends_with(".md") || old_path.ends_with(".MD") {
        destination
    } else {
        destination
            .strip_suffix(".md")
            .or_else(|| destination.strip_suffix(".MD"))
            .unwrap_or(destination)
    };
    let destination = if span.wiki {
        destination.to_string()
    } else {
        encode_markdown_path(destination)
    };
    Some(LinkPatch {
        range: span.start + parts.path.start..span.start + old_fragment.end,
        replacement: format!(
            "{destination}{}{}",
            &raw[parts.path.end..old_fragment.start],
            fragment.unwrap_or(&raw[old_fragment.clone()])
        ),
    })
}

pub(super) fn encode_markdown_path(path: &str) -> String {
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

fn encode_fragment(fragment: &str) -> String {
    fragment
        .split('#')
        .map(|part| match part.strip_prefix('^') {
            Some(id) => format!("^{}", encode_markdown_path(id)),
            None => encode_markdown_path(part),
        })
        .collect::<Vec<_>>()
        .join("#")
}

pub(super) fn link_targets_block(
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
    let Some((target_path, fragment)) = raw_link_parts(raw, span) else {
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
pub(super) fn mentions_anchor(text: &str, anchor: &str) -> bool {
    let needle = anchor.as_bytes();
    !needle.is_empty()
        && text
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

pub(super) fn matching_link_patches(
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
            splice_link(raw, &span, destination, Some(&format!("^{anchor}")))
        })
        .collect()
}

pub(super) fn link_targets_note(
    vault: &Vault,
    note: &str,
    span: &LinkSpan,
    text: &str,
    source_note: &str,
) -> bool {
    let Some(raw) = text.get(span.start..span.end) else {
        return false;
    };
    let Some((target, _)) = raw_link_parts(raw, span) else {
        return false;
    };
    if target.is_empty() {
        return note == source_note;
    }
    vault
        .resolve_link(&crate::markdown::link_name(&target, span.kind))
        .is_some_and(|entry| entry.path == source_note)
}

/// Whether a link's fragment names the heading at `path`: by its whole path or any tail of
/// it, the way following a link finds a heading.
pub(super) fn fragment_targets_heading(fragment: &str, path: &str) -> bool {
    let tails = std::iter::successors(Some(path), |path| {
        path.split_once('#').map(|(_, tail)| tail)
    });
    !fragment.starts_with('^')
        && tails
            .into_iter()
            .any(|tail| fragment.eq_ignore_ascii_case(tail))
}

pub(super) fn matching_extracted_link_patches(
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
            let (_, written) = raw_link_parts(raw, &span)?;
            let fragment = if span.wiki {
                written
            } else {
                percent_decode(&written)
            };
            let anchor = context.anchors.iter().find(|anchor| {
                fragment
                    .strip_prefix('^')
                    .is_some_and(|id| id.eq_ignore_ascii_case(anchor))
            });
            let fragment = match anchor {
                Some(anchor) => format!("^{anchor}"),
                // Following takes the first heading in the note that matches, so one before
                // the section keeps the link.
                None if context
                    .earlier_headings
                    .iter()
                    .any(|path| fragment_targets_heading(&fragment, path)) =>
                {
                    return None;
                }
                None => context
                    .headings
                    .iter()
                    .find(|heading| fragment_targets_heading(&fragment, &heading.source))?
                    .destination
                    .clone(),
            };
            // A Markdown URL encodes the new fragment as it does the path; `#` and `^` stay.
            let fragment = if span.wiki {
                fragment
            } else {
                encode_fragment(&fragment)
            };
            splice_link(raw, &span, &context.destination, Some(&fragment))
        })
        .collect()
}

pub(super) fn qualify_extracted_self_links(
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
            splice_link(raw, &span, &context.source_note, None)
        })
        .collect::<Vec<_>>();
    apply_patches(&moved_text, &patches)
}

pub(super) fn apply_patches(source: &str, patches: &[LinkPatch]) -> Result<String> {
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

pub(super) fn shift_before(position: usize, patches: &[LinkPatch]) -> usize {
    let delta: isize = patches
        .iter()
        .filter(|patch| patch.range.end <= position)
        .map(|patch| {
            patch.replacement.len() as isize - (patch.range.end - patch.range.start) as isize
        })
        .sum();
    position.saturating_add_signed(delta)
}
