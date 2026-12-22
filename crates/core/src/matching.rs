//! Which blocks of a changed note are the blocks it had before, where the evidence leaves
//! one answer (REQ-IDN-20). Pure: no catalog and no files.

use std::collections::{BTreeSet, HashMap};

use crate::fingerprint::{BlockFingerprint, identity_text};
use crate::markdown::{Analysis, Block};
use crate::source_offset::Kept;

/// Beyond this many old times new blocks, what the other rules leave is all review
/// (`docs/contracts/defaults.toml`).
pub(crate) const ALIGNMENT_CELLS_MAX: usize = 4_000_000;

/// What matching knows of one block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Piece {
    /// The block's type and its own text: not its child blocks, anchor, checkbox state,
    /// line endings or Unicode form.
    pub own: String,
    pub anchor: Option<String>,
    /// How many blocks, starting with this one, make up its section or list item.
    /// 1 for every other block.
    pub span: usize,
}

/// The byte ranges of each block that are its own: not those of its child blocks.
fn own_ranges(source: &str, analysis: &Analysis) -> Vec<Vec<(usize, usize)>> {
    let blocks = &analysis.blocks;
    blocks
        .iter()
        .enumerate()
        .map(|(at, block)| {
            let mut own = Vec::new();
            let mut taken = (block.byte_start as usize).min(source.len());
            let end = (block.byte_end as usize).min(source.len());
            for child in blocks[at + 1..]
                .iter()
                .take_while(|child| child.byte_start < block.byte_end)
            {
                let (start, stop) = (child.byte_start as usize, child.byte_end as usize);
                if start >= taken {
                    own.push((taken, start.min(end)));
                    taken = stop.min(end);
                }
            }
            own.push((taken, end));
            own
        })
        .collect()
}

/// How many blocks make up the section or list item that starts at `at`.
fn span(blocks: &[Block], at: usize) -> usize {
    let block = &blocks[at];
    let rest = blocks[at + 1..].iter();
    match block.kind {
        "heading" => {
            let depth = block.enclosing_headings.len();
            1 + rest
                .take_while(|next| next.kind != "heading" || next.enclosing_headings.len() > depth)
                .count()
        }
        "list_item" => {
            1 + rest
                .take_while(|child| child.byte_start < block.byte_end)
                .count()
        }
        _ => 1,
    }
}

pub(crate) fn outline(source: &str, analysis: &Analysis) -> Vec<Piece> {
    analysis
        .blocks
        .iter()
        .zip(own_ranges(source, analysis))
        .enumerate()
        .map(|(at, (block, ranges))| {
            let own = ranges
                .iter()
                .filter_map(|&(from, to)| source.get(from..to))
                .collect::<String>();
            let kind = if block.task_status.is_some() {
                "task"
            } else {
                block.kind
            };
            let text = identity_text(block, own.trim_end());
            let hash = BlockFingerprint::new("", &[], kind, text.trim_end(), 0).content_hash;
            Piece {
                own: format!("{kind} {hash}"),
                anchor: block.anchor.clone(),
                span: span(&analysis.blocks, at),
            }
        })
        .collect()
}

/// One version of a note, parsed.
pub(crate) struct Version<'a> {
    pub source: &'a str,
    pub analysis: &'a Analysis,
}

/// As `match_blocks`, for an edit made in the app, which also says what text it left:
/// `kept` from the editor, or else whatever the two texts alone decide.
pub(crate) fn match_edit(
    old: Version<'_>,
    new: Version<'_>,
    kept: Option<&[Kept]>,
) -> Vec<Option<usize>> {
    let before = outline(old.source, old.analysis);
    let after = outline(new.source, new.analysis);
    let mut pairs = Pairs {
        of_new: vec![None; after.len()],
        old_taken: vec![false; before.len()],
    };
    keep_anchored(&before, &after, &mut pairs);
    match kept {
        Some(kept) => keep_surviving(&old, &new, kept, false, &mut pairs),
        None => {
            let kept = unchanged_ends(old.source, new.source);
            keep_surviving(&old, &new, &kept, true, &mut pairs);
        }
    }
    keep_whole_parts(&before, &after, &mut pairs);
    keep_unique(&before, &after, &mut pairs);
    keep_aligned(&before, &after, &mut pairs);
    if kept.is_none() {
        keep_rewritten_in_place(&old, &new, &mut pairs);
    }
    pairs.of_new
}

/// What two texts share at both ends, leaving out what could belong to either.
fn unchanged_ends(old: &str, new: &str) -> Vec<Kept> {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let shorter = a.len().min(b.len());
    let same_start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let same_end = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (head, tail) = if same_start + same_end <= shorter {
        (same_start, same_end)
    } else {
        (shorter - same_end, shorter - same_start)
    };
    let head = (0..=head)
        .rev()
        .find(|&at| old.is_char_boundary(at))
        .unwrap_or(0);
    let tail = (0..=tail)
        .rev()
        .find(|&len| old.is_char_boundary(old.len() - len))
        .unwrap_or(0);
    vec![
        Kept {
            old: 0,
            new: 0,
            len: head,
        },
        Kept {
            old: old.len() - tail,
            new: new.len() - tail,
            len: tail,
        },
    ]
}

/// The bytes where the line's Markdown marker ends: quote, list, task and heading marks.
fn marker_len(line: &str) -> usize {
    let mut rest = line.trim_start();
    loop {
        let after = rest
            .strip_prefix('>')
            .or_else(|| rest.strip_prefix("- "))
            .or_else(|| rest.strip_prefix("* "))
            .or_else(|| rest.strip_prefix("+ "))
            .or_else(|| {
                let digits = rest.trim_start_matches(|c: char| c.is_ascii_digit());
                (digits.len() < rest.len())
                    .then(|| {
                        digits
                            .strip_prefix(". ")
                            .or_else(|| digits.strip_prefix(") "))
                    })
                    .flatten()
            })
            .or_else(|| {
                let mut chars = rest.strip_prefix('[')?.chars();
                chars.next()?;
                chars.as_str().strip_prefix(']')
            })
            .or_else(|| {
                let text = rest.trim_start_matches('#');
                (text.len() < rest.len() && text.starts_with(' ')).then_some(text)
            });
        match after {
            Some(after) => rest = after.trim_start(),
            None => return line.len() - rest.len(),
        }
    }
}

/// The text a person typed into a block, as (byte position, character): no markers, no
/// anchor, and only letters and digits where it has any.
fn typed_text(source: &str, ranges: &[(usize, usize)], anchor: Option<&str>) -> Vec<(usize, char)> {
    let mut found = Vec::new();
    for &(from, to) in ranges {
        let mut at = from;
        for line in source
            .get(from..to)
            .unwrap_or_default()
            .split_inclusive('\n')
        {
            let mut text = &line[marker_len(line)..];
            if let Some(anchor) = anchor
                && let Some(before) = text.trim_end().strip_suffix(anchor)
                && let Some(before) = before.strip_suffix('^')
            {
                text = before;
            }
            let start = at + marker_len(line);
            found.extend(
                text.char_indices()
                    .filter(|(_, c)| !c.is_whitespace())
                    .map(|(byte, c)| (start + byte, c)),
            );
            at += line.len();
        }
    }
    if found.iter().any(|(_, c)| c.is_alphanumeric()) {
        found.retain(|(_, c)| c.is_alphanumeric());
    }
    found
}

/// The runs of letters and digits in a text.
fn words(text: &[(usize, char)]) -> impl Iterator<Item = &[(usize, char)]> {
    text.chunk_by(|a, b| a.0 + a.1.len_utf8() == b.0)
        .filter(|word| word.iter().all(|(_, c)| c.is_alphanumeric()))
}

/// Old text found in one new block, which holds old text from no other block.
fn keep_surviving(
    old: &Version<'_>,
    new: &Version<'_>,
    kept: &[Kept],
    guessed: bool,
    pairs: &mut Pairs,
) {
    let mut owners = own_ranges(new.source, new.analysis)
        .into_iter()
        .enumerate()
        .flat_map(|(block, ranges)| ranges.into_iter().map(move |(from, to)| (from, to, block)))
        .filter(|(from, to, _)| from < to)
        .collect::<Vec<_>>();
    owners.sort_unstable();
    let owner = |at: usize| {
        let after = owners.partition_point(|&(from, _, _)| from <= at);
        let &(_, to, block) = owners.get(after.checked_sub(1)?)?;
        (at < to).then_some(block)
    };
    let mut kept = kept.to_vec();
    kept.sort_unstable_by_key(|run| run.old);
    let moved = |at: usize| {
        let after = kept.partition_point(|run| run.old <= at);
        let run = kept.get(after.checked_sub(1)?)?;
        (at < run.old + run.len).then(|| run.new + (at - run.old))
    };
    let mut went_to = vec![BTreeSet::new(); old.analysis.blocks.len()];
    let mut came_from = vec![BTreeSet::new(); new.analysis.blocks.len()];
    for (at, ranges) in own_ranges(old.source, old.analysis).iter().enumerate() {
        let anchor = old.analysis.blocks[at].anchor.as_deref();
        let text = typed_text(old.source, ranges, anchor);
        // Text guessed from the two ends alone counts only when a whole word of it, or
        // all of it, is left: a few shared letters are chance.
        if guessed
            && !text.iter().all(|&(byte, _)| moved(byte).is_some())
            && !words(&text).any(|word| word.iter().all(|&(byte, _)| moved(byte).is_some()))
        {
            continue;
        }
        for &(byte, _) in &text {
            if let Some(to) = moved(byte).and_then(owner) {
                went_to[at].insert(to);
                came_from[to].insert(at);
            }
        }
    }
    for (from, to) in went_to.iter().enumerate() {
        if let (1, Some(&to)) = (to.len(), to.first())
            && came_from[to].len() == 1
        {
            pairs.keep(from, to);
        }
    }
}

/// Text that is all still there, once, was moved by the edit rather than replaced.
fn keep_unique(old: &[Piece], new: &[Piece], pairs: &mut Pairs) {
    fn texts(pieces: &[Piece]) -> HashMap<&str, usize> {
        once(
            pieces
                .iter()
                .enumerate()
                .map(|(at, piece)| (at, piece.own.as_str())),
        )
    }
    let before = texts(old);
    for (text, at) in texts(new) {
        if let Some(&from) = before.get(text) {
            pairs.keep(from, at);
        }
    }
}

/// One block left unmatched on each side of the same gap, still sharing a word.
fn keep_rewritten_in_place(old: &Version<'_>, new: &Version<'_>, pairs: &mut Pairs) {
    let shared = |from: usize, to: usize| {
        let text = |version: &Version<'_>, at: usize| {
            let ranges = &own_ranges(version.source, version.analysis)[at];
            let anchor = version.analysis.blocks[at].anchor.as_deref();
            words(&typed_text(version.source, ranges, anchor))
                .map(|word| word.iter().map(|(_, c)| c).collect::<String>())
                .collect::<BTreeSet<_>>()
        };
        old.analysis.blocks[from].kind == new.analysis.blocks[to].kind
            && !text(old, from).is_disjoint(&text(new, to))
    };
    let mut start = 0;
    let mut low = 0;
    while start < pairs.of_new.len() {
        let end = (start..pairs.of_new.len())
            .find(|&at| pairs.of_new[at].is_some())
            .unwrap_or(pairs.of_new.len());
        let high = pairs
            .of_new
            .get(end)
            .copied()
            .flatten()
            .unwrap_or(pairs.old_taken.len());
        if end == start + 1 && low < high {
            let mut free = (low..high).filter(|&at| !pairs.old_taken[at]);
            if let (Some(from), None) = (free.next(), free.next())
                && shared(from, start)
            {
                pairs.keep(from, start);
            }
        }
        low = high + 1;
        start = end + 1;
    }
}

/// For each new block, the old block it keeps without asking.
pub(crate) fn match_blocks(old: &[Piece], new: &[Piece]) -> Vec<Option<usize>> {
    let mut pairs = Pairs {
        of_new: vec![None; new.len()],
        old_taken: vec![false; old.len()],
    };
    keep_anchored(old, new, &mut pairs);
    keep_whole_parts(old, new, &mut pairs);
    keep_aligned(old, new, &mut pairs);
    pairs.of_new
}

struct Pairs {
    of_new: Vec<Option<usize>>,
    old_taken: Vec<bool>,
}

impl Pairs {
    fn keep(&mut self, old: usize, new: usize) {
        if !self.old_taken[old] && self.of_new[new].is_none() {
            self.old_taken[old] = true;
            self.of_new[new] = Some(old);
        }
    }
}

/// Where each key occurs, for the keys that occur once.
fn once<K: std::hash::Hash + Eq>(keys: impl Iterator<Item = (usize, K)>) -> HashMap<K, usize> {
    let mut found = HashMap::<K, (usize, usize)>::new();
    for (at, key) in keys {
        found.entry(key).or_insert((at, 0)).1 += 1;
    }
    found
        .into_iter()
        .filter_map(|(key, (at, count))| (count == 1).then_some((key, at)))
        .collect()
}

fn keep_anchored(old: &[Piece], new: &[Piece], pairs: &mut Pairs) {
    fn anchors(pieces: &[Piece]) -> HashMap<&str, usize> {
        once(
            pieces
                .iter()
                .enumerate()
                .filter_map(|(at, piece)| Some((at, piece.anchor.as_deref()?))),
        )
    }
    let before = anchors(old);
    for (anchor, at) in anchors(new) {
        if let Some(&from) = before.get(anchor) {
            pairs.keep(from, at);
        }
    }
}

/// A section or an item with children that reads the same, once, before and after.
fn keep_whole_parts(old: &[Piece], new: &[Piece], pairs: &mut Pairs) {
    fn part(pieces: &[Piece], at: usize) -> Vec<(&str, usize)> {
        pieces[at..at + pieces[at].span]
            .iter()
            .map(|piece| (piece.own.as_str(), piece.span))
            .collect()
    }
    fn parts(pieces: &[Piece]) -> HashMap<Vec<(&str, usize)>, usize> {
        once(
            (0..pieces.len())
                .filter(|&at| pieces[at].span > 1)
                .map(|at| (at, part(pieces, at))),
        )
    }
    let before = parts(old);
    let mut found = parts(new)
        .into_iter()
        .filter_map(|(key, at)| before.get(&key).map(|&from| (at, from)))
        .collect::<Vec<_>>();
    // Outer parts first, as they are first in the note.
    found.sort_unstable();
    for (at, from) in found {
        for step in 0..new[at].span {
            pairs.keep(from + step, at + step);
        }
    }
}

/// The pairs that every longest alignment of the remaining blocks makes.
fn keep_aligned(old: &[Piece], new: &[Piece], pairs: &mut Pairs) {
    let mut before = (0..old.len())
        .filter(|&at| !pairs.old_taken[at])
        .collect::<Vec<_>>();
    let mut after = (0..new.len())
        .filter(|&at| pairs.of_new[at].is_none())
        .collect::<Vec<_>>();

    // Ends that read the same, with text found once on each side, are in every longest
    // alignment. Taking them off keeps the table small for an ordinary edit.
    for _end in 0..2 {
        let mut counts = HashMap::<&str, (usize, usize)>::new();
        for &at in &before {
            counts.entry(&old[at].own).or_default().0 += 1;
        }
        for &at in &after {
            counts.entry(&new[at].own).or_default().1 += 1;
        }
        let same = before
            .iter()
            .zip(&after)
            .take_while(|&(&from, &at)| {
                old[from].own == new[at].own && counts[old[from].own.as_str()] == (1, 1)
            })
            .count();
        for (from, at) in before.drain(..same).zip(after.drain(..same)) {
            pairs.keep(from, at);
        }
        before.reverse();
        after.reverse();
    }

    let (rows, columns) = (before.len(), after.len());
    if rows == 0 || columns == 0 || rows.saturating_mul(columns) > ALIGNMENT_CELLS_MAX {
        return;
    }
    let equal = |row: usize, column: usize| old[before[row]].own == new[after[column]].own;
    let width = columns + 1;
    // Longest alignment of what comes before, and of what comes from, each position.
    let mut head = vec![0u32; (rows + 1) * width];
    for row in 0..rows {
        for column in 0..columns {
            head[(row + 1) * width + column + 1] = if equal(row, column) {
                head[row * width + column] + 1
            } else {
                head[row * width + column + 1].max(head[(row + 1) * width + column])
            };
        }
    }
    let mut tail = vec![0u32; (rows + 1) * width];
    for row in (0..rows).rev() {
        for column in (0..columns).rev() {
            tail[row * width + column] = if equal(row, column) {
                tail[(row + 1) * width + column + 1] + 1
            } else {
                tail[(row + 1) * width + column].max(tail[row * width + column + 1])
            };
        }
    }
    let longest = tail[0];
    for column in 0..columns {
        let can_be_left_out = (0..=rows)
            .any(|row| head[row * width + column] + tail[row * width + column + 1] == longest);
        if can_be_left_out {
            continue;
        }
        let mut partners = (0..rows).filter(|&row| {
            equal(row, column)
                && head[row * width + column] + 1 + tail[(row + 1) * width + column + 1] == longest
        });
        if let (Some(row), None) = (partners.next(), partners.next()) {
            pairs.keep(before[row], after[column]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::analyze;

    /// The pairs kept without asking, as (old line, new line). Lists only wrap their items
    /// and are left out.
    fn kept(old: &str, new: &str) -> Vec<(u32, u32)> {
        let (before, after) = (analyze(old), analyze(new));
        let mut pairs = match_blocks(&outline(old, &before), &outline(new, &after))
            .into_iter()
            .enumerate()
            .filter_map(|(new_at, old_at)| {
                let old = &before.blocks[old_at?];
                (old.kind != "list").then(|| (old.line_start, after.blocks[new_at].line_start))
            })
            .collect::<Vec<_>>();
        pairs.sort_unstable();
        pairs
    }

    #[test]
    fn one_longest_alignment_keeps_its_pairs() {
        // An identical block inserted above: only the lower one can follow `intro`.
        assert_eq!(
            kept("intro\n\ncall back\n", "call back\n\nintro\n\ncall back\n"),
            [(1, 3), (3, 5)]
        );
        // The first of two copies deleted, with a block between them.
        assert_eq!(
            kept(
                "call back\n\nmiddle\n\ncall back\n",
                "middle\n\ncall back\n"
            ),
            [(3, 1), (5, 3)]
        );
    }

    #[test]
    fn identical_blocks_ask_when_the_answer_could_be_either() {
        assert_eq!(kept("call back\n", "call back\n\ncall back\n"), []);
        assert_eq!(kept("call back\n\ncall back\n", "call back\n"), []);
        assert_eq!(
            kept(
                "## Log\n\nstandup\n",
                "## Log\n\nstandup\n\n## Log\n\nstandup\n"
            ),
            []
        );
    }

    #[test]
    fn a_whole_unique_section_or_item_keeps_its_ids_wherever_it_went() {
        assert_eq!(
            kept(
                "- Alpha\n  - done\n- Bravo\n  - done\n",
                "- Bravo\n  - done\n- Alpha\n  - done\n"
            ),
            [(1, 3), (2, 4), (3, 1), (4, 2)]
        );
        assert_eq!(
            kept(
                "# Plan\n\n## Next\n\nalpha\n\nbravo\n",
                "# Plan 2027\n\n## Next\n\nalpha\n\nbravo\n"
            ),
            [(3, 3), (5, 5), (7, 7)]
        );
    }

    #[test]
    fn an_authored_anchor_keeps_its_block_through_a_rewrite_or_a_move() {
        assert_eq!(kept("old wording ^a1\n", "new words ^a1\n"), [(1, 1)]);
        assert_eq!(
            kept(
                "# One\n\ntext ^k1\n\n# Two\n",
                "# One\n\n# Two\n\nother ^k1\n"
            ),
            [(1, 1), (3, 5), (5, 3)]
        );
        // An anchor written twice names nothing; only the unchanged `two` is kept.
        assert_eq!(
            kept("one ^a\n\ntwo\n", "two\n\nchanged ^a\n\nother ^a\n"),
            [(3, 1)]
        );
    }

    #[test]
    fn rewritten_split_merged_and_swapped_text_asks() {
        assert_eq!(kept("alpha\n\nbravo\n", "alpha\n\ncharlie\n"), [(1, 1)]);
        assert_eq!(kept("one two\n", "one\n\ntwo\n"), []);
        assert_eq!(kept("one\n\ntwo\n", "one two\n"), []);
        assert_eq!(kept("alpha\n\nbravo\n", "bravo\n\nalpha\n"), []);
    }

    #[test]
    fn a_checkbox_line_endings_unicode_form_and_children_do_not_count() {
        assert_eq!(kept("- [ ] send it\n", "- [x] send it\r\n"), [(1, 1)]);
        assert_eq!(kept("caf\u{e9}\n", "cafe\u{301}\n"), [(1, 1)]);
        assert_eq!(
            kept("- Alpha\n  - done\n", "- Alpha\n  - undone\n"),
            [(1, 1)]
        );
    }

    #[test]
    fn a_long_note_with_one_changed_block_keeps_the_rest() {
        let old = (0..5000)
            .map(|n| format!("item {n}\n\n"))
            .collect::<String>();
        let new = old.replace("item 2500\n", "entry\n");
        assert_eq!(kept(&old, &new).len(), 4999);
    }
}
