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

## Status on 2026-12-14

Code audited: `main` at 7cfa1cb. An item is one build slice (`docs/build-playbook.md`) or one gap decision (D129–D154). It scores 1 when built with automated tests, 0.5 when partly built, 0 when missing. Checked by reading code and test names, not by running the app.

**92 of 108 (85%),** updated after #133 (D126) and the desktop extension wiring. Slices 71 of 82; decisions 21 of 26. This is a count of items, not of effort: the remaining items are larger than average, W7 above all.

W5 was rescored on 2026-12-15. The migration runner (#145) and `notes context` (#154) were built after the count above. `notes query <view-id> | --expr` and the `context.compile` Host request were added with the W5 finishing change. Only the W5 row was rechecked; the other rows still describe 7cfa1cb.

| Part | Score | Not finished |
| --- | --- | --- |
| Stage 0, baseline | 8 / 8 | |
| Stage 1, app data and transfer | 11 / 11 | |
| Stage 2, metadata and editing | 11 / 11 | |
| Stage 3, queries and relations | 9.5 / 10 | Saved-view writebacks and drag-to-connect have no UI |
| Stage 4, sessions and Live Preview | 7 / 7 | |
| W1, workspace | 5 / 6 | Board and graph panels; block extraction and the other constructor triggers |
| W2, tokens and themes | 4 / 5 | Window materials: only the platform report exists |
| W3, visual rules | 3.5 / 4 | Canvas nodes do not use rule styles |
| W4, extensions | 5 / 5 | |
| W5, CLI | 5 / 5 | |
| W6, canvas | 2 / 4 | Edge layer with write-back; optional WebGPU renderer |
| W7, collaboration | 0 / 6 | Not started beyond the trace spike report |

### Gap decisions not finished

| Decision | Gap | Score | Lane |
| --- | --- | --- | --- |
| D129 | A rename onto a taken path is refused; a note recreated at a deleted path gets no review | 0.5 | F |
| D130 | A block app value does not require a minted ID | 0 | F |
| D140 | Reviews have Confirm and Dismiss, but are not in the `diagnostics` panel and do not survive a restart | 0.5 | A2 |
| D144 | `on_connect` checks no domain or range | 0 | A2 |
| D153 | A formula still beats an authored value on the current note | 0 | F |
| D154 | No `--window-material` token | 0 | C |

The other twenty (D131–D139, D141–D143, D145–D152) are built. FIX-D139c, a cost fix to D139, is queued in F.

## Not verified

No manual run of the app. Windows and Linux WebViews, real IME input, native drag images and popover anchoring, cloud-provider round trips, evicted files and network drives are unmeasured; see `docs/spikes/`. Case-sensitive rename was checked on a temporary volume only.
