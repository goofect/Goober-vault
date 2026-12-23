//! Finding the links that point at what moved, and rewriting them.

use std::ops::Range;

use crate::index::IndexReader;
use crate::markdown::{Block, LinkSpan, link_spans};
use crate::note::Revision;
use crate::source_offset::SourceOffsetMap;
use crate::vault::Vault;
use crate::{Error, Result};

use super::{ExtractedHeading, ExtractedLinkContext, LinkPatch};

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

pub(super) fn raw_link_parts(raw: &str, wiki: bool) -> Option<(String, String, bool)> {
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

pub(super) fn rewrite_link(
    raw: &str,
    wiki: bool,
    destination: &str,
    anchor: &str,
) -> Option<String> {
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
            let replacement = rewrite_link(raw, span.wiki, destination, anchor)?;
            Some(LinkPatch {
                range: span.start..span.end,
                replacement,
            })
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

pub(super) fn rewrite_note_path(raw: &str, wiki: bool, destination: &str) -> Option<String> {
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

pub(super) fn rewrite_heading_link(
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

pub(super) fn fragment_targets_heading(fragment: &str, heading: &ExtractedHeading) -> bool {
    !fragment.starts_with('^')
        && (fragment.eq_ignore_ascii_case(&heading.source)
            || heading
                .source
                .rsplit_once('#')
                .is_some_and(|(_, last)| fragment.eq_ignore_ascii_case(last)))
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
            Some(LinkPatch {
                range: span.start..span.end,
                replacement: rewrite_note_path(raw, span.wiki, &context.source_note)?,
            })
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
