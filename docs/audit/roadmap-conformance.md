# Roadmap conformance audit

Code audited: `main` at b151ae6. Method: seven read-only passes by area, then fixes with a failing test first. Where the committed roadmap and the newer uncommitted draft disagreed, neither was chosen.

## Fixed

- Catalog and transfer: checkpoint ancestry, atomic writes, retirement cutoff, import into a parent of the source, extensions in backup.
- Write path: case-only rename overwrite, identities on trash and link rewrites, block-move recovery and nested blocks, unreadable referrer on open, cross-note moves.
- Editor: restored drafts, CRLF, mirrors, embed cycles, task statuses, make portable.
- Metadata: demote guard, inline brackets, enum types, property keys, undeclared rows, merge modes, scope chain, block adds.
- Queries: unindexed candidates, scan limits, candidate formulas, info diagnostics, inverse keys, column reset, live refresh, `where` from the renderer, `in_degree`, type errors, CLI exit codes.
- Layouts and keymap: panel kinds, `when` variables, unbinding, diagnostics, command registry, cursor path, workspace state, fallback panels.

The index schema version moved from 19 to 20.

## Status on 2026-12-13

The committed roadmap (D129–D152) answers all but one of the earlier questions. Items marked done were checked against the code by search and reading, not by running the app.

**Still being built** (queued in `tools/lanes/lanes.json`):

| Gap | Decision | Lane |
| --- | --- | --- |
| A note recreated at a deleted path; rename onto a taken path | D129 | F |
| Block app values need a minted ID | D130 | F |
| Finish and Dismiss buttons for an incomplete block move | D131 | A2 |
| Block locations after merging incomparable checkpoints | D139 | F |
| Rejected checkpoints shown in the app | D138 | A2 |
| Orphan reviews lost on restart | D140 | A2 |
| `on_connect` domain and range checks | D144 | A2 |
| Property events use `parents`, not `heads` and `value_type` | D137, 4.3 | F |

**Needs a decision**

- Authored values beat formulas on linked notes, while the formula wins on the current note. The roadmap does not say which is right. Not re-checked in code.

**Done since the audit:** D103 (merge modes in the view, cache and resolver), D131 core, D132, D133, D134, D135, D136, D138 and D152, D141, D142, D143, D145, D146, the note relink UI, the W2a theme loader, the three-panel fallback layout, and the section 10 tests for D32, D42, D76 and D104.

## Not verified

No manual run of the app. Case-sensitive rename was checked on a temporary volume only. Windows and Linux paths, the no-hard-link fallback and cloud eviction are untested. The D137 line-ending rule for a lone CR was not re-checked.
