# W8 L0 — ranking, index size and index time

Status: **partial**. The harness is built and has run on a synthetic corpus only. The
spec's L0 exit (one representative encyclopedia, about 20 hand-labeled notes) still
needs a real work and labels chosen by the owner. Nothing below is a measurement of a
real encyclopedia.

## Harness

- `crates/library/examples/l0_harness.rs` indexes a work in a temporary data folder,
  once full and once light, and reports index time, index size, bytes per article,
  precision at 5 and recall at 5.
- Synthetic run: `cargo run --release -p notes-library --example l0_harness`
  (`L0_SIZES=1000,10000` by default).
- Real run: `... --example l0_harness -- <source> <labels.json>`, where `labels.json` is
  `[{"note": "/path/note.md", "relevant": ["article-id", ...]}]`. Article ids are the
  source path without extension (spec section 16).
- `crates/library/tests/ranking.rs` is the regression check (spec section 12): 400
  synthetic articles, 20 labeled notes, floors just under the synthetic baseline.

## Synthetic corpus

Articles and notes are generated from neutral syllables (`tests/support/synthetic.rs`).
Each note names one article by title, one by alias only, and describes a third with its
distinctive words only. So three articles are relevant per note and P@5 cannot exceed 0.6.

## Results (synthetic, release build, cloud container, 2026-12-16)

| Run | Articles | Index time (s) | Index size | Bytes per article | P@5 | R@5 | Named | Aliased | Described |
|---|---|---|---|---|---|---|---|---|---|
| synthetic 1000 full | 1000 | 0.35 | 1.7 MB | 1659 | 0.600 | 1.000 | 1.00 | 1.00 | 1.00 |
| synthetic 1000 light | 1000 | 0.32 | 1.1 MB | 1065 | 0.600 | 1.000 | 1.00 | 1.00 | 1.00 |
| synthetic 10000 full | 10000 | 3.91 | 14.3 MB | 1428 | 0.600 | 1.000 | 1.00 | 1.00 | 1.00 |
| synthetic 10000 light | 10000 | 3.37 | 7.6 MB | 761 | 0.600 | 1.000 | 1.00 | 1.00 | 1.00 |

Source sizes: 0.4 MB (1,000 articles) and 4.1 MB (10,000). Synthetic articles are short
(about 400 bytes), so the index is several times the source; real articles are longer
and the ratio will be different.

## What the harness found

- Before this run, a note that mentioned an article only by its alias never got that
  article (Aliased 0.00 in full mode). Mentions in the note's text were matched against
  titles only. They are now matched against aliases and redirects too (`suggest.rs`).
- Graph proximity (`LinkedFromTopResult`, weight 0.25) fills the remaining slots with
  neighbors of the top results. On the synthetic set they are never relevant. Whether
  that holds on a real work is the main open question for the weights.

## Recommendation (provisional until the real run)

- **Formats:** folder (Markdown/HTML) and EPUB first, as built. ZIM waits for
  `w8-zim-readers.md`.
- **Storage:** one SQLite + FTS5 database per work outside the vault, as built. At about
  1.4 KB per short article, a 6-million-article encyclopedia would need roughly 9 GB in
  full mode and 5 GB light. Real articles have longer bodies, so expect more for full
  mode; the light mode and disk budget exist for this.
- **Weights:** keep the defaults in `rank.rs`. Revisit `graph` (0.25) after the real
  labeled run; lower it if neighbors crowd out relevant articles.
- **Next step:** the owner picks one work and labels about 20 notes; run the harness on
  it and replace the floors in `tests/ranking.rs` with the real baseline.
