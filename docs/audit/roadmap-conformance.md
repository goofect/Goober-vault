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

## Update on 2026-12-15: W2b and W6

The table below was counted before several merged PRs. For W2b and W6, `main` now has:

- **W6.** Edge layer with `on_connect` write-back (#136), D144 domain and range confirmation (#156), the optional WebGPU and Canvas2D renderer (#141), rule styles on canvas nodes (#147). Then: zoom (Ctrl or Cmd with the wheel, a trackpad pinch, `+`, `-`, `0`, a toolbar with Fit) and arranging cards (a Move control on each card, dragged or moved with the arrow keys). Moves go through the `canvas_cards_move` host command, which sends card IDs and coordinates only, keeps the rest of the view file, stores a unique canonical card in `positions`, and conflicts on a stale hash. Cards are added (the open note, or a text card) and removed from the canvas toolbar and each card (`canvas_cards_edit`; removing a card never touches its note). Obsidian `.canvas` files import as a new canvas view from the command palette (`canvas_import`, binding indexed notes to their identities, never replacing a view) and export to a new `.canvas` file at the vault root (`canvas_export`, with current paths and no app IDs, never replacing a file). Not built: a CLI entry for import and export, editing a text card's text, and binding a block subpath to its block identity on import.
- **W2b.** The token and shell resolution (#134). Then: the shell reports the material it applied (`window_material_refresh`) and resolves it again when the window regains focus, so OS reduced transparency turned on while the app runs clears it. The renderer sets `data-window-material` on the root, and docks, dock strips, the sidebar and the status bar show the material through a tint of `--surface-elevated`. The tint is the smallest that keeps `--text-primary` and `--text-secondary` at 4.5:1 over every backdrop the material can show; if none does, chrome stays opaque. Editor, canvas and main-area surfaces stay opaque.
- **Not run (D107).** Material placement, tint and contrast on macOS and Windows, and canvas pan and zoom with 2,000 cards in a real WebView, were not run. The backdrop ranges assumed for Mica and vibrancy (light appearance 0.65 to 1, dark 0 to 0.35 per sRGB channel) are estimates; acrylic uses the full range.

Other rows may also be out of date: D129, D130, D140, D144, D153 and D154 have fixes merged (#137, #149, #144, #156, #163, #134), and W1 and W5 have later slices merged. They were not re-audited here.

## Status on 2026-12-14

Code audited: `main` at 7cfa1cb. An item is one build slice (`docs/build-playbook.md`) or one gap decision (D129–D154). It scores 1 when built with automated tests, 0.5 when partly built, 0 when missing. Checked by reading code and test names, not by running the app.

**95 of 108 (88%),** updated after #133 (D126) and the desktop extension wiring, then for W2, W5 and W6 on 2026-12-15. Slices 74 of 82; decisions 21 of 26. This is a count of items, not of effort: the remaining items are larger than average, W7 above all.

W5 was rescored on 2026-12-15. The migration runner (#145) and `notes context` (#154) were built after the count above. `notes query <view-id> | --expr` and the `context.compile` Host request were added with the W5 finishing change. The W2 and W6 rows follow the update above. The other rows still describe 7cfa1cb.

| Part | Score | Not finished |
| --- | --- | --- |
| Stage 0, baseline | 8 / 8 | |
| Stage 1, app data and transfer | 11 / 11 | |
| Stage 2, metadata and editing | 11 / 11 | |
| Stage 3, queries and relations | 9.5 / 10 | Saved-view writebacks and drag-to-connect have no UI |
| Stage 4, sessions and Live Preview | 7 / 7 | |
| W1, workspace | 5 / 6 | Board and graph panels; block extraction and the other constructor triggers |
| W2, tokens and themes | 5 / 5 | W2b built (#134, then this change); native runs are `not run` (see below) |
| W3, visual rules | 3.5 / 4 | Canvas nodes do not use rule styles |
| W4, extensions | 5 / 5 | |
| W5, CLI | 5 / 5 | |
| W6, canvas | 4 / 4 | 2,000-node pan and zoom smoothness is unmeasured |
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

## Update on 2026-12-18: the table above is stale

Rechecked against `main` at fb6ad65 by reading code and test names. Merged since the 2026-12-14 table: the fix slices D129, D130, D140, D144 and D153 (all have tests; the Gap table above no longer applies), W1 boards, group headers and constructor triggers, W3.1 style tags, W2c.2 and W2c.6a, W5 query and context, the W7 Yrs logs (#193), and W8 (#195). Saved-view writebacks, the W2c hooks, layout edits and the Yrs binding are in open pull requests.

Block extraction to a new note (D80) is now wired through the Host and a palette command. The preview now lists inherited values, a carry-over choice and lost promoted edges. Not built: the block context menu entry (the editor has no block context menu).

Checks on this date (Linux, as a non-root user for the permission tests): Rust tests, UI tests, typecheck, bindings and the bundle budget pass. Clippy failed on a no-op `drop` that newer toolchains deny; fixed. Not run: native Tauri windows, Windows and macOS.
