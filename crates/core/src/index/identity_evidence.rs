//! Matching current blocks to durable identities: previous identities, evidence and candidates.

use super::*;

pub(super) fn renamed_file_by_identity(
    tx: &Transaction<'_>,
    gone: &[(String, Row)],
    block_ids: &[String],
) -> rusqlite::Result<Option<usize>> {
    if block_ids.is_empty() || gone.is_empty() {
        return Ok(None);
    }
    let current = block_ids.iter().map(String::as_str).collect::<HashSet<_>>();
    let mut stmt = tx.prepare_cached("SELECT block_id FROM blocks WHERE file_id=?1")?;
    let mut best = 0usize;
    let mut candidate = None;
    let mut tied = false;
    for (index, (_, row)) in gone.iter().enumerate() {
        let old_ids = stmt.query_map([&row.id], |record| record.get::<_, String>(0))?;
        let mut overlap = 0usize;
        for id in old_ids {
            if current.contains(id?.as_str()) {
                overlap += 1;
            }
        }
        if overlap > best {
            best = overlap;
            candidate = Some(index);
            tied = false;
        } else if overlap > 0 && overlap == best {
            tied = true;
        }
    }
    Ok((best > 0 && !tied).then_some(candidate).flatten())
}

pub(super) fn legacy_identity_ids(
    fingerprints: &[crate::catalog::BlockFingerprint],
) -> Result<Vec<String>> {
    fingerprints
        .iter()
        .map(|fingerprint| {
            let encoded =
                serde_json::to_vec(fingerprint).map_err(|e| Error::Catalog(e.to_string()))?;
            Ok(format!("legacy:{}", blake3::hash(&encoded).to_hex()))
        })
        .collect()
}

pub(super) fn previous_block_identities(
    conn: &Connection,
    paths: &HashSet<String>,
    all: bool,
    catalog: &Catalog,
) -> Result<Vec<PreviousBlockIdentity>> {
    if !all && paths.is_empty() {
        return Ok(Vec::new());
    }
    let sql = if all {
        "SELECT f.path,b.block_id,b.authored_anchor FROM blocks b JOIN files f ON f.file_id=b.file_id ORDER BY f.path,b.ordinal"
    } else {
        "SELECT f.path,b.block_id,b.authored_anchor FROM blocks b JOIN files f ON f.file_id=b.file_id WHERE f.path=?1 ORDER BY b.ordinal"
    };
    let mut stmt = conn.prepare(sql)?;
    let mut previous_rows = Vec::new();
    let mut append_rows = |mut rows: rusqlite::Rows<'_>| -> Result<()> {
        while let Some(row) = rows.next()? {
            previous_rows.push((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ));
        }
        Ok(())
    };
    if all {
        append_rows(stmt.query([])?)?;
    } else {
        for path in paths {
            append_rows(stmt.query([path])?)?;
        }
    }
    let relevant_ids = previous_rows
        .iter()
        .map(|(_, block_id, _)| block_id.clone())
        .collect::<HashSet<_>>();
    let fingerprints_by_id = catalog.identity_fingerprints_by_id(&relevant_ids)?;
    let mut identities = previous_rows
        .into_iter()
        .filter_map(|(path, block_id, anchor)| {
            let candidates = fingerprints_by_id.get(&block_id)?;
            let fingerprint = candidates
                .iter()
                .find(|candidate| candidate.path == path)
                .or_else(|| candidates.first())
                .cloned()?;
            Some(PreviousBlockIdentity {
                block_id,
                path,
                anchor,
                fingerprint,
            })
        })
        .collect::<Vec<_>>();
    identities.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.block_id.cmp(&b.block_id))
    });
    Ok(identities)
}

pub(super) fn current_identity_evidence(
    vault: &Vault,
    tx: &Transaction<'_>,
    previous: &[PreviousBlockIdentity],
) -> Result<Vec<CurrentBlockIdentity>> {
    let wanted_anchors = previous
        .iter()
        .filter_map(|identity| identity.anchor.as_deref())
        .filter(|anchor| !anchor.is_empty())
        .map(str::to_string)
        .collect::<HashSet<_>>();
    let wanted_hashes = previous
        .iter()
        .map(|identity| identity.fingerprint.content_hash.clone())
        .collect::<HashSet<_>>();
    let wanted_paths = previous
        .iter()
        .map(|identity| identity.path.as_str())
        .collect::<HashSet<_>>();
    let mut stmt = tx.prepare(
        "SELECT b.block_id,b.authored_anchor FROM blocks b JOIN files f ON f.file_id=b.file_id
         WHERE f.path=?1 ORDER BY b.ordinal",
    )?;
    let mut evidence = Vec::new();
    for entry in vault.notes() {
        let Ok((file, _lossy)) = vault.read_note_lossy(&entry.path) else {
            continue;
        };
        let text = file.text_lossy();
        let analysis = analyze(&text);
        let fingerprints =
            crate::fingerprint::block_fingerprints_in(vault.root(), &entry.path, &text, &analysis);
        let rows = stmt.query_map([&entry.path], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        for ((fingerprint, block), row) in fingerprints.into_iter().zip(&analysis.blocks).zip(rows)
        {
            let (block_id, anchor) = row?;
            let excerpt = text
                .get(block.byte_start as usize..block.byte_end as usize)
                .unwrap_or_default()
                .trim_end()
                .chars()
                .take(EXCERPT_CHARS)
                .collect();
            if anchor
                .as_deref()
                .is_some_and(|anchor| wanted_anchors.contains(anchor))
                || wanted_hashes.contains(&fingerprint.content_hash)
                // A rewritten block is found among its old neighbours by its words.
                || wanted_paths.contains(entry.path.as_str())
            {
                evidence.push(CurrentBlockIdentity {
                    block_id,
                    path: entry.path.clone(),
                    anchor,
                    fingerprint,
                    line: block.line_start,
                    excerpt,
                });
            }
        }
    }
    evidence.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.line.cmp(&b.line)));
    Ok(evidence)
}

/// The blocks a vanished ID may belong to: those of its own note first (REQ-IDN-14), then
/// those of other notes. The flag says it looks moved to the one block elsewhere.
pub(super) fn identity_candidates(
    evidence: &[CurrentBlockIdentity],
    previous: &PreviousBlockIdentity,
    excerpt: Option<&str>,
) -> (Vec<IdentityCandidate>, bool) {
    let anchor = previous
        .anchor
        .as_deref()
        .filter(|anchor| !anchor.is_empty());
    let same_anchor =
        |current: &CurrentBlockIdentity| anchor.is_some() && current.anchor.as_deref() == anchor;
    let same_text = |current: &CurrentBlockIdentity| {
        current.fingerprint.content_hash == previous.fingerprint.content_hash
    };
    let candidate = |current: &CurrentBlockIdentity, matched_by: IdentityMatch| IdentityCandidate {
        block_id: current.block_id.clone(),
        path: current.path.clone(),
        matched_by,
        line: current.line,
        excerpt: current.excerpt.clone(),
        content: current.fingerprint.content_hash.clone(),
    };

    // In its own note, only a block that has no ID of its own can take this one.
    let own = || {
        evidence.iter().filter(|current| {
            current.path == previous.path
                && current.block_id != previous.block_id
                && current
                    .block_id
                    .starts_with(crate::catalog::PROVISIONAL_PREFIX)
        })
    };
    let mut candidates = own()
        .filter_map(|current| {
            let matched_by = if same_anchor(current) {
                IdentityMatch::AuthoredAnchor
            } else if same_text(current) {
                IdentityMatch::ContentHash
            } else {
                return None;
            };
            Some(candidate(current, matched_by))
        })
        .collect::<Vec<_>>();
    if candidates.is_empty()
        && let Some(excerpt) = excerpt
    {
        let old = words(excerpt);
        candidates = own()
            .filter(|current| {
                let shared = old.intersection(&words(&current.excerpt)).count();
                shared > 0 && shared * 2 >= old.len()
            })
            .map(|current| candidate(current, IdentityMatch::SimilarText))
            .collect();
    }
    let in_its_note = !candidates.is_empty();

    let elsewhere = || {
        evidence.iter().filter(|current| {
            current.path != previous.path && current.block_id != previous.block_id
        })
    };
    let mut moved = elsewhere()
        .filter(|current| same_anchor(current))
        .map(|current| candidate(current, IdentityMatch::AuthoredAnchor))
        .collect::<Vec<_>>();
    let by_anchor = !moved.is_empty();
    if !by_anchor {
        moved = elsewhere()
            .filter(|current| same_text(current))
            .map(|current| candidate(current, IdentityMatch::ContentHash))
            .collect();
    }
    let stayed = evidence.iter().any(|current| {
        current.path == previous.path
            && if by_anchor {
                same_anchor(current)
            } else {
                same_text(current)
            }
    });
    let short = excerpt.is_some_and(|text| text.chars().count() < SHORT_LINE_CHARS);
    if !by_anchor && short && (stayed || moved.len() > 1) {
        moved.clear();
    }
    let probable_move = moved.len() == 1 && !stayed && !in_its_note;
    candidates.append(&mut moved);
    (candidates, probable_move)
}

/// The words of a text, in one case.
fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}
