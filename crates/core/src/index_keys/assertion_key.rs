//! The durable key of one relation assertion (`relation_edges.assertion_key`), which catalog
//! qualifiers attach to. It never contains a sibling ordinal, so inserting or reordering text
//! above a relation cannot orphan its qualifiers (INV-ANCHOR-01).
//!
//! Precedence, strongest first:
//! 1. an authored `^anchor`, or an already minted durable block id, on the relation;
//! 2. the relation is the only one with its (scope, predicate, target);
//! 3. otherwise a fingerprint of the normalized line and qualifier content, plus the rank
//!    among relations whose content is identical. The result asks for a `^id`
//!    (Make portable) before catalog-backed qualifiers are attached.

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertedRelation {
    pub source_scope_id: String,
    pub source_entity_id: String,
    pub predicate: String,
    pub target_canonical_id: String,
    /// An authored `^anchor` or a durable block id on the relation, if any.
    pub anchor: Option<String>,
    /// The relation's own line plus its qualifier text, as written.
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertionKey {
    pub key: String,
    /// The relation shares scope, predicate and target with another and has no anchor, so
    /// catalog-backed qualifiers on it are fragile. Surface a diagnostic suggesting `^id`.
    pub suggest_portable_anchor: bool,
}

/// Keys for every relation of one note, in source order. Each result sits at the same index
/// as its input. A key depends only on the relation's own fields and, for duplicates, on how
/// many identical-content siblings come before it, never on its position among other items.
pub fn assign_keys(relations: &[AssertedRelation]) -> Vec<AssertionKey> {
    let mut group_sizes: HashMap<(&str, &str, &str), usize> = HashMap::new();
    for relation in relations {
        *group_sizes
            .entry((
                &relation.source_scope_id,
                &relation.predicate,
                &relation.target_canonical_id,
            ))
            .or_default() += 1;
    }
    let mut seen_content: HashMap<(&str, &str, &str, String), u32> = HashMap::new();
    relations
        .iter()
        .map(|relation| {
            if let Some(anchor) = &relation.anchor {
                return AssertionKey {
                    key: hash(&[
                        b"anchor",
                        relation.source_entity_id.as_bytes(),
                        relation.predicate.as_bytes(),
                        relation.target_canonical_id.as_bytes(),
                        anchor.as_bytes(),
                    ]),
                    suggest_portable_anchor: false,
                };
            }
            let size = group_sizes[&(
                relation.source_scope_id.as_str(),
                relation.predicate.as_str(),
                relation.target_canonical_id.as_str(),
            )];
            if size == 1 {
                return AssertionKey {
                    key: hash(&[
                        b"unique",
                        relation.source_entity_id.as_bytes(),
                        relation.predicate.as_bytes(),
                        relation.target_canonical_id.as_bytes(),
                    ]),
                    suggest_portable_anchor: false,
                };
            }
            let content = normalize_content(&relation.content);
            let rank = seen_content
                .entry((
                    &relation.source_scope_id,
                    &relation.predicate,
                    &relation.target_canonical_id,
                    content.clone(),
                ))
                .or_default();
            let occurrence = rank.to_string();
            *rank += 1;
            AssertionKey {
                key: hash(&[
                    b"content",
                    relation.source_entity_id.as_bytes(),
                    relation.predicate.as_bytes(),
                    relation.target_canonical_id.as_bytes(),
                    content.as_bytes(),
                    occurrence.as_bytes(),
                ]),
                suggest_portable_anchor: true,
            }
        })
        .collect()
}

/// NFC, trimmed, with every run of whitespace collapsed, so indentation or trailing spaces
/// do not change a duplicate's key.
fn normalize_content(content: &str) -> String {
    content
        .nfc()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// 16 bytes of BLAKE3 as hex. Each field is length-prefixed so `("ab","c")` and `("a","bc")`
/// cannot collide.
fn hash(fields: &[&[u8]]) -> String {
    let mut hasher = blake3::Hasher::new();
    for field in fields {
        hasher.update(&(field.len() as u64).to_le_bytes());
        hasher.update(field);
    }
    let digest = hasher.finalize();
    digest.as_bytes()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relation(
        predicate: &str,
        target: &str,
        anchor: Option<&str>,
        content: &str,
    ) -> AssertedRelation {
        AssertedRelation {
            source_scope_id: "s".into(),
            source_entity_id: "e".into(),
            predicate: predicate.into(),
            target_canonical_id: target.into(),
            anchor: anchor.map(str::to_owned),
            content: content.into(),
        }
    }

    #[test]
    fn a_unique_relation_does_not_move_when_items_are_inserted_above_it() {
        let target = relation("depends_on", "Beta", None, "- depends_on:: [[Beta]]");
        let before = assign_keys(std::slice::from_ref(&target));
        let mut above: Vec<AssertedRelation> = (0..3)
            .map(|n| relation("owner", &format!("T{n}"), None, "- owner:: x"))
            .collect();
        above.push(target);
        let after = assign_keys(&above);
        assert_eq!(after[3].key, before[0].key);
        assert!(!after[3].suggest_portable_anchor);
    }

    #[test]
    fn an_anchor_beats_everything_and_survives_reordering() {
        let anchored = |content: &str| relation("p", "T", Some("a1"), content);
        let other = relation("p", "T", Some("a2"), "- p:: [[T]]");
        let first = assign_keys(&[anchored("- p:: [[T]]"), other.clone()]);
        let swapped = assign_keys(&[other, anchored("- p::   [[T]] edited")]);
        assert_eq!(first[0].key, swapped[1].key, "content edits do not matter");
        assert_ne!(first[0].key, first[1].key);
        assert!(!first[0].suggest_portable_anchor);
    }

    #[test]
    fn duplicates_are_told_apart_by_content_not_position_and_flagged() {
        let one = relation("p", "T", None, "- p:: [[T]]\n  - since:: 2020");
        let two = relation("p", "T", None, "- p:: [[T]]\n  - since:: 2024");
        let forward = assign_keys(&[one.clone(), two.clone()]);
        let reversed = assign_keys(&[two, one]);
        assert_eq!(forward[0].key, reversed[1].key);
        assert_eq!(forward[1].key, reversed[0].key);
        assert_ne!(forward[0].key, forward[1].key);
        assert!(forward.iter().all(|k| k.suggest_portable_anchor));
    }

    #[test]
    fn identical_duplicates_get_distinct_ranked_keys() {
        let same = relation("p", "T", None, "- p:: [[T]]");
        let keys = assign_keys(&[same.clone(), same.clone(), same]);
        let unique: std::collections::BTreeSet<_> = keys.iter().map(|k| &k.key).collect();
        assert_eq!(unique.len(), 3);
    }

    #[test]
    fn whitespace_and_indentation_do_not_change_a_duplicates_key() {
        let a = relation("p", "T", None, "- p:: [[T]]");
        let b = relation("p", "T", None, "- q:: [[U]]");
        let tidy = assign_keys(&[a.clone(), b.clone()]);
        let mut spaced = a;
        spaced.content = "   - p::   [[T]]  ".into();
        let loose = assign_keys(&[spaced, b]);
        assert_eq!(tidy[0].key, loose[0].key);
    }

    #[test]
    fn keys_differ_across_fields_and_never_collide_by_concatenation() {
        let a = assign_keys(&[relation("ab", "c", None, "")]);
        let b = assign_keys(&[relation("a", "bc", None, "")]);
        assert_ne!(a[0].key, b[0].key);
        assert_eq!(a[0].key.len(), 32);
    }
}
