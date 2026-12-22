//! Keeping block identities across app edits and moves.

use super::*;

pub(super) fn fingerprint_group_key(fingerprint: &BlockFingerprint) -> String {
    serde_json::json!({
        "path": fingerprint.path,
        "heading_path": fingerprint.heading_path,
        "kind": fingerprint.kind,
        "content_hash": fingerprint.content_hash,
    })
    .to_string()
}

pub(crate) fn snapshot_block_identities(
    catalog: &Catalog,
    path: &str,
    source: &str,
) -> BlockIdentitySnapshot {
    let analysis = analyze(source);
    BlockIdentitySnapshot {
        fingerprints: catalog.fingerprints(path, source, &analysis),
        kinds: analysis
            .blocks
            .iter()
            .map(|block| {
                if block.task_status.is_some() {
                    "task".to_string()
                } else {
                    block.kind.to_string()
                }
            })
            .collect(),
        anchors: analysis
            .blocks
            .iter()
            .map(|block| block.anchor.clone())
            .collect(),
        primary_anchors: analysis
            .blocks
            .iter()
            .map(|block| block.anchor_status == Some(AnchorStatus::Primary))
            .collect(),
    }
}

/// Carries generated block IDs across a successful app edit. Exact fingerprints and
/// unique authored anchors are matched first. Changed blocks are paired by order only
/// inside intervals bounded by those stable matches and only when the interval shape
/// remains the same.
pub(crate) fn preserve_app_edit_identities(
    catalog: &Catalog,
    path: &str,
    old_source: &str,
    new_source: &str,
) -> Result<()> {
    let old = snapshot_block_identities(catalog, path, old_source);
    let new = snapshot_block_identities(catalog, path, new_source);
    preserve_identity_snapshots(catalog, &old, &new)
}

pub(crate) fn preserve_moved_note_identities(
    catalog: &Catalog,
    old: &BlockIdentitySnapshot,
    new_path: &str,
    new_source: &str,
) -> Result<()> {
    let new = snapshot_block_identities(catalog, new_path, new_source);
    preserve_identity_snapshots(catalog, old, &new)
}

pub(super) fn preserve_identity_snapshots(
    catalog: &Catalog,
    old: &BlockIdentitySnapshot,
    new: &BlockIdentitySnapshot,
) -> Result<()> {
    let old_fingerprints = &old.fingerprints;
    let new_fingerprints = &new.fingerprints;
    if old_fingerprints.is_empty() || new_fingerprints.is_empty() {
        return Ok(());
    }

    let mut old_by_anchor = HashMap::<String, Vec<usize>>::new();
    let mut new_by_anchor = HashMap::<String, Vec<usize>>::new();
    for ordinal in 0..old.anchors.len() {
        if old.primary_anchors[ordinal]
            && let Some(anchor) = &old.anchors[ordinal]
        {
            old_by_anchor
                .entry(anchor.to_lowercase())
                .or_default()
                .push(ordinal);
        }
    }
    for ordinal in 0..new.anchors.len() {
        if new.primary_anchors[ordinal]
            && let Some(anchor) = &new.anchors[ordinal]
        {
            new_by_anchor
                .entry(anchor.to_lowercase())
                .or_default()
                .push(ordinal);
        }
    }

    let mut pairs = Vec::<(usize, usize)>::new();
    let mut matched_old = HashSet::new();
    let mut matched_new = HashSet::new();
    for (anchor, old_ordinals) in &old_by_anchor {
        let Some(new_ordinals) = new_by_anchor.get(anchor) else {
            continue;
        };
        if old_ordinals.len() == 1 && new_ordinals.len() == 1 {
            let pair = (old_ordinals[0], new_ordinals[0]);
            pairs.push(pair);
            matched_old.insert(pair.0);
            matched_new.insert(pair.1);
        }
    }

    let mut old_group_counts = HashMap::<String, usize>::new();
    let mut new_group_counts = HashMap::<String, usize>::new();
    for fingerprint in old_fingerprints {
        *old_group_counts
            .entry(fingerprint_group_key(fingerprint))
            .or_default() += 1;
    }
    for fingerprint in new_fingerprints {
        *new_group_counts
            .entry(fingerprint_group_key(fingerprint))
            .or_default() += 1;
    }
    let mut new_by_fingerprint = HashMap::<String, VecDeque<usize>>::new();
    for (ordinal, fingerprint) in new_fingerprints.iter().enumerate() {
        if new_group_counts.get(&fingerprint_group_key(fingerprint))
            == old_group_counts.get(&fingerprint_group_key(fingerprint))
        {
            new_by_fingerprint
                .entry(fingerprint.key()?)
                .or_default()
                .push_back(ordinal);
        }
    }
    for (ordinal, fingerprint) in old_fingerprints.iter().enumerate() {
        if matched_old.contains(&ordinal)
            || old_group_counts.get(&fingerprint_group_key(fingerprint))
                != new_group_counts.get(&fingerprint_group_key(fingerprint))
        {
            continue;
        }
        let Some(new_ordinal) = new_by_fingerprint
            .get_mut(&fingerprint.key()?)
            .and_then(VecDeque::pop_front)
        else {
            continue;
        };
        if !matched_new.contains(&new_ordinal) {
            pairs.push((ordinal, new_ordinal));
            matched_old.insert(ordinal);
            matched_new.insert(new_ordinal);
        }
    }

    // Keep exact matches even if blocks moved, and use their longest increasing subset
    // as boundaries for safe positional matching of changed blocks between them.
    pairs.sort_by_key(|(old, _)| *old);
    let mut tails = Vec::<usize>::new();
    let mut tail_pair = Vec::<usize>::new();
    let mut predecessor = vec![None; pairs.len()];
    for (pair_index, (_, new_ordinal)) in pairs.iter().enumerate() {
        let position = tails.partition_point(|value| value < new_ordinal);
        if position > 0 {
            predecessor[pair_index] = Some(tail_pair[position - 1]);
        }
        if position == tails.len() {
            tails.push(*new_ordinal);
            tail_pair.push(pair_index);
        } else {
            tails[position] = *new_ordinal;
            tail_pair[position] = pair_index;
        }
    }
    let mut anchors = Vec::new();
    let mut at = tail_pair.last().copied();
    while let Some(pair_index) = at {
        anchors.push(pairs[pair_index]);
        at = predecessor[pair_index];
    }
    anchors.reverse();

    let mut boundaries = anchors;
    boundaries.push((old_fingerprints.len(), new_fingerprints.len()));
    let mut previous = None::<(usize, usize)>;
    for next in boundaries {
        let old_start = previous.map_or(0, |(old, _)| old + 1);
        let new_start = previous.map_or(0, |(_, new)| new + 1);
        let old_count = next.0.saturating_sub(old_start);
        let new_count = next.1.saturating_sub(new_start);
        if old_count == new_count {
            let interval = (0..old_count)
                .map(|offset| (old_start + offset, new_start + offset))
                .collect::<Vec<_>>();
            let compatible = interval.iter().all(|(old_index, new_index)| {
                !matched_old.contains(old_index)
                    && !matched_new.contains(new_index)
                    && old.kinds[*old_index] == new.kinds[*new_index]
            });
            if compatible {
                for (old, new) in interval {
                    pairs.push((old, new));
                    matched_old.insert(old);
                    matched_new.insert(new);
                }
            }
        }
        if next.0 < old_fingerprints.len() && next.1 < new_fingerprints.len() {
            previous = Some(next);
        }
    }

    // Only blocks that already carry a minted identity have anything to preserve;
    // saving a note must not mint (and so write) identities for every other block.
    let mut transitions = Vec::new();
    for (old, new) in pairs {
        let from = &old_fingerprints[old];
        let to = &new_fingerprints[new];
        if from == to {
            continue;
        }
        let Some(id) = &catalog.identity_for(from)? else {
            continue;
        };
        if catalog
            .identity_for(to)?
            .is_some_and(|existing| existing != *id)
        {
            continue;
        }
        transitions.push((id.clone(), from.clone(), to.clone()));
    }
    catalog.transition_identities(&transitions)
}
