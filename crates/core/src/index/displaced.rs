//! Notes whose text left their path between two scans (REQ-IDN-04, REQ-IDN-12).

use super::*;
use unicode_normalization::UnicodeNormalization;

/// Releases a path that now holds another note, before identities are handed out. A note's
/// data then waits for review instead of attaching to whatever took its place. At `opening`,
/// a note replaced while the app was closed counts too.
pub(super) fn release_displaced_notes(
    conn: &Connection,
    vault: &Vault,
    catalog: &Catalog,
    opening: bool,
) -> Result<()> {
    follow_renamed_forms(vault, catalog)?;
    let carrying = catalog.carrying_note_ids();
    let paths = vault
        .notes()
        .map(|note| note.path.as_str())
        .collect::<HashSet<_>>();
    for identity in catalog.note_identity_records() {
        let (false, true, Some(expected)) = (
            identity.orphaned,
            carrying.contains(&identity.id) && paths.contains(identity.path.as_str()),
            identity.content_hash.as_deref(),
        ) else {
            continue;
        };
        let Ok(revision) = vault.note_revision(&identity.path) else {
            continue;
        };
        // Only a change this device sees: a record may arrive before its text (REQ-IDN-18).
        let indexed: Option<String> = conn
            .query_row(
                "SELECT content_hash FROM files WHERE path=?1",
                [&identity.path],
                |row| row.get(0),
            )
            .optional()?;
        if revision.hash == expected || indexed.is_none_or(|hash| hash == revision.hash) {
            continue;
        }
        if !opening && !text_went_elsewhere(vault, catalog, &identity.path, expected) {
            continue;
        }
        let mut held = conn
            .prepare_cached(
                "SELECT b.identity_key FROM blocks b JOIN files f ON f.file_id=b.file_id
                 WHERE f.path=?1 AND b.identity_key IS NOT NULL",
            )?
            .query_map([&identity.path], |row| row.get::<_, String>(0))?
            .filter_map(|key| serde_json::from_str::<BlockFingerprint>(&key.ok()?).ok())
            .map(|fingerprint| fingerprint.content_hash)
            .collect::<HashSet<_>>();
        held.extend(
            catalog
                .recorded_note_blocks(&identity.id)
                .into_iter()
                .map(|block| block.fingerprint.content_hash),
        );
        let Ok(file) = vault.read_note(&identity.path) else {
            continue;
        };
        let text = file.text_lossy();
        let kept = catalog
            .fingerprints(&identity.path, &text, &analyze(&text))
            .iter()
            .any(|fingerprint| held.contains(&fingerprint.content_hash));
        if !held.is_empty() && !kept {
            catalog.release_note(&identity.id, &identity.path)?;
        }
    }
    Ok(())
}

/// Whether the text last seen at `path` is now at another path that did not already have it.
fn text_went_elsewhere(vault: &Vault, catalog: &Catalog, path: &str, expected: &str) -> bool {
    vault.notes().any(|note| {
        note.path != path
            && vault
                .note_revision(&note.path)
                .is_ok_and(|revision| revision.hash == expected)
            && catalog
                .note_identity_for_path(&note.path)
                .is_none_or(|other| other.content_hash.as_deref() != Some(expected))
    })
}

/// A name respelled in another Unicode form is the same name (REQ-IDN-21).
fn follow_renamed_forms(vault: &Vault, catalog: &Catalog) -> Result<()> {
    let records = catalog.note_identity_records();
    let live = records
        .iter()
        .filter(|identity| !identity.orphaned)
        .map(|identity| identity.path.as_str())
        .collect::<HashSet<_>>();
    for path in &live {
        if !vault.confirms_note_gone(path) {
            continue;
        }
        let form = path.nfc().collect::<String>();
        let respelled = vault
            .notes()
            .find(|note| !live.contains(note.path.as_str()) && note.path.nfc().eq(form.chars()));
        if let Some(note) = respelled {
            catalog.transition_note_identity(path, &note.path)?;
        }
    }
    Ok(())
}
