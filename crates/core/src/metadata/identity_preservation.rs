//! Keeping block identities across app edits and moves.

use super::*;
use crate::catalog::{Made, SeenNote, recorded_blocks};
use crate::matching::{Version, match_edit};
use crate::source_offset::Kept;

pub(crate) fn snapshot_block_identities(
    catalog: &Catalog,
    path: &str,
    source: &str,
) -> BlockIdentitySnapshot {
    let analysis = analyze(source);
    BlockIdentitySnapshot {
        fingerprints: catalog.fingerprints(path, source, &analysis),
        source: source.to_string(),
    }
}

/// Carries block IDs across a successful app edit that wrote a whole text.
pub(crate) fn preserve_app_edit_identities(
    catalog: &Catalog,
    path: &str,
    old_source: &str,
    new_source: &str,
) -> Result<()> {
    let old = snapshot_block_identities(catalog, path, old_source);
    carry_app_edit(catalog, &old, path, new_source, AppEdit::default())
}

pub(crate) fn preserve_moved_note_identities(
    catalog: &Catalog,
    old: &BlockIdentitySnapshot,
    new_path: &str,
    new_source: &str,
) -> Result<()> {
    carry_app_edit(catalog, old, new_path, new_source, AppEdit::default())
}

/// What a write path knows about its edit beyond the two texts.
#[derive(Default)]
pub(crate) struct AppEdit<'a> {
    /// What the editor's transactions left of the old text.
    pub kept: Option<&'a [Kept]>,
    /// A block the edit rewrote in its place, by its ordinal before and after.
    pub target: Option<usize>,
}

/// Every write path of the app ends here (REQ-IDN-05): the IDs of the whole note follow
/// the edit, and the new text is recorded as the app made it.
pub(crate) fn carry_app_edit(
    catalog: &Catalog,
    old: &BlockIdentitySnapshot,
    path: &str,
    new_source: &str,
    edit: AppEdit<'_>,
) -> Result<()> {
    let mut before = Vec::with_capacity(old.fingerprints.len());
    for fingerprint in &old.fingerprints {
        before.push(
            catalog
                .identity_for(fingerprint)?
                .map(|id| (id, fingerprint.clone())),
        );
    }
    // Only blocks that already carry a stored ID have anything to carry; a write must not
    // mint (and so sync) IDs for every other block.
    if before.iter().all(Option::is_none) {
        return Ok(());
    }
    let old_analysis = analyze(&old.source);
    let analysis = analyze(new_source);
    let fingerprints = catalog.fingerprints(path, new_source, &analysis);
    let mut pairs = match_edit(
        Version {
            source: &old.source,
            analysis: &old_analysis,
        },
        Version {
            source: new_source,
            analysis: &analysis,
        },
        edit.kept,
    );
    if let Some(at) = edit.target.filter(|&at| at < pairs.len()) {
        for pair in &mut pairs {
            if *pair == Some(at) {
                *pair = None;
            }
        }
        pairs[at] = Some(at);
    }
    catalog.carry_matched(&before, &pairs, &fingerprints, true)?;
    let Some(note_id) = catalog.note_identity_for_path(path).map(|note| note.id) else {
        return Ok(());
    };
    let ids = catalog.identities_or_provisional(&fingerprints, new_source)?;
    catalog.record_revisions(
        &[SeenNote {
            note_id,
            path: path.to_string(),
            text: blake3::hash(new_source.as_bytes()).to_hex().to_string(),
            blocks: recorded_blocks(&analysis, &fingerprints, &ids, new_source),
        }],
        Made::App,
    )
}
