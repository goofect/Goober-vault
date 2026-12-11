# Stage 4 audit and plan: CodeMirror sessions, live mirrors, Live Preview

Spec: `docs/implementation-roadmap.md` §2 (invariant 4, parser roles), §7.1–7.6, §10
(“Editor and live mirrors”), D6, D7, D16, D22, D23, D44. Audited against the working
tree on 2026-12-07.

## Preconditions

| Precondition | State |
| --- | --- |
| Stages 2–3 core closeout and D22 property patch path. | The latest full check passes; stage audits retain later W1/W5 UI work and explicitly unmeasured provider/platform checks. D52 note IDs are minted during indexing and now flow from `NoteSource` into the editor registry. D33 inspector guard and same-storage batch controls are implemented; the CLI transition path is W5 work, and the task-status picker remains W1 work. |
| A committed baseline. | Committed; the macOS spike ran on `011d887`. |
| A WASM toolchain for the D16 measurement (Comrak compiled to WASM). | Installed and used by the spike: `wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.130. A scratch Comrak 1.3.0 build produced a 417 KiB module (not a spike measurement). |
| A real WebView for frame-budget, scroll and IME measurements. | The harness runs inside the Tauri app; macOS done, Windows and Linux not run. |

## What the code has now

| Roadmap requirement | Where it lives now (or “missing”) | Status |
| --- | --- | --- |
| 7.2 CodeMirror 6 with `@lezer/markdown`; Markdown text is the document. | `app/src/features/editor/extensions.ts`, `markdownSyntax.ts` | ok |
| 7.2 One canonical source session per note, keyed by the vault ID and the note's catalog entity ID (D52, D67); a not-yet-indexed file uses vault ID plus path until its ID is minted; revision, ChangeSet stream and shared undo owned by the session; per-view selection and viewport. | `VaultSession::read_note_source` returns the indexed catalog ID; `EditorSession` promotes its temporary path key and `registry.ts` rekeys by vault ID plus note ID. ID collisions across active paths refuse to load rather than merge. | done: `note_session_identity::first_index_assigns_catalog_ids_and_note_reads_return_them`; `note_session_identity::read_only_index_ids_stay_in_memory_and_are_returned_to_the_editor`; `session.test.ts` indexed-ID and collision cases; `registry.test.ts` promotion, collision, and rename cases |
| 7.2 An in-app rename keeps the session through the identity transition; an external rename detaches it, keeps its draft, and shows the file as missing until the relink is confirmed (5.1). | Core `FileRenamed.in_app` distinguishes app moves from external moves; the registry rekeys app moves, and external moves leave the session at its old path in a removed conflict | ok |
| 7.2 Transclusion edits save the target note with its own revision. | Each mirror acquires the target's canonical `EditorSession`; edits enter its shared history and revision-checked save queue | ok |
| 7.2 ChangeSets tagged with source note and origin (for W7). | The canonical session annotates editor transactions with source path and origin; peer view transactions carry the same annotation | ok |
| 7.2 Core `LiveDoc` per open session, fed through `SourceOffsetMap`, Comrak reparse, ranges tagged with the session revision. | `crates/core/src/live.rs`, `VaultSession::live_*`, Tauri `live_*`, and `features/editor/liveSync.ts` | ok |
| 7.2, D44 Debounced `LiveDoc` (~150 ms idle), coalesced ChangeSets; buffer chosen in the spike with LF/CRLF/lone-CR rules and cheap UTF-8↔UTF-16. | `SourceOffsetMap` handles all three terminators and UTF-16 offsets; `LiveSync` coalesces at 150 ms; no rope | ok |
| 7.3 Block embeds `![[Note#^id]]` and `![[#^id]]`, resolved by ID through aliases, sliced from the target's session; slice bounds mapped through edits; re-resolve on move. | `embed_load` resolves block identities through catalog aliases and returns portable anchor/heading hints; the mirror resolves current ranges from the target session's `LiveParse` | ok |
| 7.3, D16 Split rejection with Comrak WASM (or IPC with optimistic apply and revert). | Synchronous CodeMirror change filter calls the Comrak WASM validator; rejected edits explain how to open the source or embed its section | ok |
| 7.3, D7 Mirrors mount near the viewport; the gate rejected static-until-focus. | Sanitized static render remains outside a 300 px viewport margin; live mirrors mount within it and unmount when they leave; no mirror-count cap | ok |
| 7.4 Path-scoped ancestor set; cycle placeholder; siblings independent. | Each nested mirror receives a copied path set; re-entry shows a cycle placeholder | ok |
| 7.5, D6 Markers hidden except on lines touched by a selection range; line styling independent of the cursor. | `livePreview.ts` reveals syntax per touched line; heading/list/callout line styling does not depend on selection | ok |
| 7.5 Rebuild only for changed ranges in the visible viewport. | `livePreviewPlugin` maps existing ranges, rebuilds changed and selection-touched lines in the viewport, and refreshes the viewport on scroll | ok |
| 7.5 Block and multi-line decorations (embeds, images, math, tables, folds) from a `StateField`, never a `ViewPlugin`. | `livePreview.ts` owns layout and multiline StateFields; `blocks.ts` owns tables/properties/math blocks; `codeFolding()` provides the fold field | ok |
| 7.5 Immutable widgets with `eq()` DOM reuse. | Widgets define `eq()` | ok |
| 7.5 Hidden inline markers in `EditorView.atomicRanges`. | The viewport plugin exposes hidden replacements as atomic ranges | ok |
| 7.5 IME: composing line's decorations unchanged; a cancelled composition keeps committed text. | `composingField` freezes block and inline decorations until the composition-end microtask; jsdom tests simulate commit/cancel | ok; no mode toggle exists under D8; real IME remains a manual platform check |
| 7.6 Clean sessions reload; dirty sessions keep the draft and conflict; write tokens recognize own writes. | `session.ts` (clean reload, dirty conflict), core `write_token.rs` | ok |
| 7.6 Three-way compare (base, draft, disk), per-hunk choice, nothing applied until confirmed. | `ThreeWayCompare.tsx`, `threeWay.ts`, and `session.ts::conflictSnapshot/applyConflictCompare`; model and stale-revision tests | ok |
| 7.6, D22 Inspector and task edits on an open note are session transactions in undo history. | Markdown inspector previews through Rust and applies through `EditorSession`; task toggles share the session history | done: D98 puts app-value edits, transition batches, and same-note promote/demote into the same ordered history (see “D98 undo across stores” below) |
| 7.6 CLI patches to a clean open note apply to all views without history and clear that session's undo. | `EditorSession.applyCliPatch` and `registry.ts::applyCliPatch` with session tests | receiver ok; CLI IPC caller deferred to W5 |
| 7.6 Remote Yrs updates with `addToHistory: false` and a remote-origin annotation. | W7; out of Stage 4 scope until W7 | deferred |

## Plan

### Step 1: the spike (7.1). Nothing else in Stage 4 is built before it passes.

A spike harness under `app/spikes/stage-4/` (a separate Vite entry, not shipped), plus
a Rust bench binary for the core measurements. Results go in
`docs/spikes/stage-4-editor.md` as `not run`, `pass`, or `fail`, per OS, with numbers.

1. **Two views, one session.** One session object owning the document and a single
   history, with two `EditorView`s. Edits from either converge; selections stay per
   view; undo in either view undoes the shared history; saves go through the
   existing revision-checked path.
2. **Block slice and nested cross-note embed.** A slice view of Note B inside Note A,
   with B's slice containing an embed of Note C. Map child ChangeSets into B's full
   document; keep bounds mapped through edits before, inside and after the slice.
3. **External changes (7.6).** Clean session reloads, dirty session conflicts, and own
   writes are recognized by write tokens, with two views and a slice open.
4. **Slice-split latency (D16).** Comrak compiled to WASM (size, cold start, per-check
   time on slices) against IPC with optimistic apply and revert (round-trip time).
5. **Large-note typing (D44).** About 10,000 words: frame budget with debounced
   `LiveDoc` sync (~150 ms idle). Only if it misses: incremental reparse, with the
   differential test against full parse.
6. **Mirror dashboard (D7).** 50 mirrored blocks: scrolling without layout thrash
   under static-until-focus, and the static→live handoff keeping caret, selection and
   IME state. If it fails, viewport-bounded mounting stays.
7. **Parser sizes.** WASM Comrak size and parse time against `@lezer/markdown` on a
   corpus of neutral fixtures.
8. **Decoration rules (D23).** StateField block decorations, `eq()` reuse, atomic
   ranges, and IME behavior, each confirmed in the harness.

Measurements 4–7 need the WASM toolchain and the running app on macOS, Windows and
Linux. The ledger records only what was run.

### Step 2: gate review

Report the ledger and decide with you: D16 (WASM or IPC), D7 (static-until-focus or
viewport mounting), the `LiveDoc` buffer, and whether incremental reparse is needed.

### Step 3: build, in this order, after the gate

1. **Core `LiveDoc`.** Per open session, fed by editor ChangeSets through
   `SourceOffsetMap`, debounced, returning block ranges tagged with the revision. Host
   commands to open, feed and close it.
2. **Session store.** One canonical session per note keyed by vault ID and the note's
   catalog entity ID (vault ID plus path until the ID is minted), surviving in-app
   renames and detaching on external ones. It owns the revision, ChangeSet stream and shared
   history, with per-view `EditorView`s. The draft registry and autosave move onto it.
3. **Decorations.** Split `livePreview.ts` into a `StateField` for block and
   multi-line decorations and a viewport-bounded `ViewPlugin` for inline ones. Add
   atomic ranges and IME guards.
4. **Block embeds and mirrors.** Block-ID resolution through aliases, slice binding,
   split rejection, the mounting strategy from the gate, and cycle sets (7.4).
5. **External changes and undo.** Three-way compare with per-hunk choice;
   inspector and task edits as session transactions (D22); CLI patches to clean
   sessions clearing history.
6. **Tests.** The §10 “Editor and live mirrors” list.

## Decisions taken

- **Harness location:** `app/spikes/stage-4/`, a separate Vite entry and its own Cargo
  workspace for the WASM build. Nothing in it is shipped or added to the app's
  dependencies.
- **Measurements:** WebDriver cannot drive macOS WKWebView (`tauri-driver` supports
  Windows and Linux only). The harness page runs itself inside the real Tauri window
  and posts its results to a dev-only endpoint on the spike's Vite server.
  `node spikes/stage-4/run.mjs` does the whole run on any OS. IME can only be simulated
  this way, so a real IME check stays a manual step.

## Gate decisions (2026-12-07)

You chose the options that give the most features. Each matches the roadmap's default,
so the spec needs no change.

- **D16:** the slice-split check uses Comrak compiled to WASM, synchronously in the
  editor. The CSP gains `'wasm-unsafe-eval'` in `script-src`, which allows WASM
  compilation only.
- **D7:** mirrors mount live editors near the viewport. Static-until-focus is not
  adopted.
- **LiveDoc buffer:** the plain buffer through `SourceOffsetMap`; no rope.
- **Incremental reparse:** not needed; full reparse stays.

## Spike gate status

The latest local macOS run and the jsdom correctness tests meet their measured
targets. The real IME handoff remains unmeasured; Windows WebView2 and Linux
WebKitGTK remain not run. Those cells are not treated as passes. See the
dated results in `docs/spikes/stage-4-editor.md`.

## Build progress

| Step | State |
| --- | --- |
| 1. Core `LiveDoc` | Done. `crates/core/src/live.rs`: exact-byte apply through `SourceOffsetMap`, full Comrak reparse, block ranges in editor UTF-16 with anchors, heading levels and section ends, and stale revisions refused. Exposed through `VaultSession::live_{open,edit,parse,close}` and Tauri `live_*`. `features/editor/liveSync.ts` debounces 150 ms, coalesces batches, keeps one request in flight, and drops stale answers; `EditorSession` feeds it and mirrors consume its revision-matched ranges. |
| 2. Session store | Done. `registry.ts::acquireSession` keys sessions by vault ID plus catalog entity ID; an unindexed note starts with vault ID plus path and promotes when the core returns its ID. The session owns history, revision, autosave, draft close handling and `LiveSync`; views apply shared transactions without history and keep independent selections. In-app rename keeps the ID key; conflicting active-path identities refuse to load. Checks passed: Rust fmt, full workspace check (280 Rust tests, clippy, typecheck, 161 UI tests), focused editor identity tests, and Host binding regeneration. |
| 3. Decorations | Done. `livePreview.ts` splits layout and multiline StateFields from viewport-bounded inline decorations; hidden replacements are atomic; `blocks.ts` defers block changes during composition; `codeFolding()` installs the fold StateField. D6 now reveals markers on every touched line while line styling stays fixed. Checks passed: Rust fmt, clippy, workspace tests; app typecheck, spike typecheck and 117 app tests. |
| 4. Block embeds and mirrors | Done. Embed completion reuses an authored anchor or writes one through the revision-checked Host command. The Host resolves block IDs through catalog aliases and returns identity hints, never reusable offsets; mirrors bind to the target session and use only its current `LiveParse` ranges. Slice changes map through full-note UTF-16 coordinates and boundary edits freeze until identity re-resolution. Comrak split validation is synchronous WASM. Static output is replaced by a live editor only within 300 px of the viewport; cycle sets are path-scoped. Clean checkouts generate ignored `app/public/generated/comrak-wasm/` via npm predev/prebuild/pretest. Checks passed: Rust fmt, clippy, workspace tests; Host binding test; app and spike typecheck, 124 app tests, native and actual WASM validation, production frontend build. |
| 5. External changes and undo | Done. `ThreeWayCompare.tsx` renders base, draft and disk with per-hunk draft/disk choices; confirmation rechecks both draft generation and disk revision before rebasing and saving. Rust prepares Markdown inspector patches against the current draft; the editor applies them through the canonical session history. Task checkbox transactions are tagged `task` and share undo. `EditorSession.applyCliPatch` and the registry entry point accept patches only for clean sessions, use revision-checked saves, update every attached view without history, and reset undo. Checks passed: Rust fmt, clippy, workspace tests, Host bindings and Appendix A cache oracle; app and spike typecheck, 136 app tests, native and actual WASM validation, production frontend build. The running CLI is still read-only; its W5 IPC caller is not present. |
| 6. §10 editor tests | Done. Added large-note `LiveDoc` and debounce cases, cursor atomicity and line-style stability, 50-embed viewport bounds, sibling/cycle coverage, multiline Unicode mapping, mounted-note routing/fan-out, and open-slice move/removal tests. Full gate passed: Rust fmt, clippy, 228 core tests and Appendix A; Host bindings verified and exported; app and spike typechecks; native and runtime WASM checks; 145 app tests; production build; `git diff --check`. |

### §10 test coverage

| Roadmap case | Coverage | Result / boundary |
| --- | --- | --- |
| Cursor reveal preserves Markdown and line styling; composition leaves decorations alone and keeps committed text on cancel. | `livePreview.test.ts`, `livePreview.views.test.ts` | Document text and line classes stay stable in jsdom; IME is simulated. Browser line-height and real IME checks stay in the macOS spike/manual platform record. |
| StateField block/multiline decorations, `eq()` DOM reuse, atomic cursor motion. | `livePreview.views.test.ts`, `livePreview.test.ts`, `blocks.test.ts` | Covered; explicit cursor-motion test skips hidden emphasis markers. |
| Host note A, transclusion B, nested target C save to their own files; cycles and sibling sets. | `mirror.integration.test.ts`, `livePreview.views.test.ts` | Covered with mounted editors, task toggles, A→B→A and self-cycle placeholders, and sibling set isolation. |
| Slice mapping before/inside/after, multiline Unicode, moved or missing identity while open, and split rejection. | `mirror.test.ts`, `mirror.integration.test.ts`, `splitCheck.test.ts`, Comrak WASM runtime harness | Covered; an open slice follows its anchor after an external move and becomes read-only when the anchor disappears. |
| Shared undo, per-view selection, clean reload, dirty conflict, three-way choices and stale compare. | `session.views.test.ts`, `session.test.ts`, `threeWay.test.ts` | Covered. |
| Session identity follows the vault ID and catalog note ID; path is only a temporary key before indexing, and duplicate active identities do not merge. | `note_session_identity.rs`, `session.test.ts`, `registry.test.ts` | First writable index and read-only in-memory index return IDs; promotion, rename stability, and collision refusal are covered. |
| Large-note `LiveDoc` and debounced feed; incremental-reparse differential equality. | `live.rs` large-note test, `liveSync.test.ts` | Large full reparse and coalesced feed covered; differential tests are not applicable because D44 chose full reparse. |
| Static-to-live caret/IME handoff and task toggles without a live editor. | — | Not applicable: D7 selected live editors near the viewport and rejected static-until-focus. Active live-mirror task edits are covered above. |
| 50 mirrors, viewport-bounded creation, ten mirrors converging, dashboard task updates all open panes. | `livePreview.views.test.ts`, `mirror.integration.test.ts`, `stage-4-editor.md` | Covered by a 50-embed viewport simulation, ten mounted views, and source-file assertions. |

## Status

Every Stage 4 build step and §10 case is implemented, including D98. What remains is
measurement only, plus work the roadmap places elsewhere: the CLI caller of the patch
receiver (W5) and remote Yrs updates (W7).

The macOS run is recorded in `docs/spikes/stage-4-editor.md`:
- Every timed row is inside budget.
- The correctness rows pass in jsdom and in WKWebView.
- The IME rows are partial: simulated only.
- Windows and Linux are not run.

Step 6 implementation passed its full gate. The compiled WASM runtime check covers
paragraphs, split paragraphs, lists, lazy list continuation, tables, nested lists, code
fences, and front matter. The real IME check and Windows/Linux runs remain manual
platform checks.

Gate choices from the user review are recorded in `docs/spikes/stage-4-editor.md`:
D16 uses synchronous Comrak WASM; D7 keeps viewport-bounded live editors; the
buffer remains the plain `SourceOffsetMap`-backed string; and incremental reparse
is not needed. The gate is not fully measured: real IME behavior and Windows and
Linux WebView runs remain open, so no result is inferred for those environments.

## Step 4 boundaries and open questions

- The clean-session CLI patch receiver is implemented, but the repository's CLI currently
  has no write subcommands or app IPC client. Roadmap W5 owns the OS-user-scoped transport;
  until that work exists, no CLI process can call the receiver. The existing CLI remains
  read-only.
- D98 (2026-12-09) settles undo for catalog-only values and moves between stores; it is
  implemented as described below. A move value between two different notes has no
  inspector control yet, and `EditorSession.moveProperty` refuses it: D98 says a move is
  one step but not in which note's history a cross-note move belongs.

## D98 undo across stores

| Requirement (§7.6, §4.3, D98) | Code | Test |
| --- | --- | --- |
| One ordered history: text, app, and move steps undo and redo in the order done; each inspector, task, or transition action is its own step. | `session.ts`: CodeMirror history keeps the order; app and move steps are effect-only markers isolated from typing, with their data in a parallel record. Inspector and task transactions are isolated. | `session.undo.test.ts` “undoes typing, a Markdown inspector edit and an app edit in the order done” |
| Undoing an app part appends a restoring `property.set`, or the clearing form (`property.retire`) when there was no value, checked against the heads the step wrote. | `catalog::restore_app_properties`, `VaultSession::restore_app_properties`, Tauri `property_app_restore`; `AppPropertyState.present` tells an explicit empty value from none | `catalog::tests::restoring_app_properties_checks_every_head_before_writing`; `session::tests::undoing_an_app_value_appends_a_restore_and_a_later_write_makes_it_stale`; “appends a restoring event…”, “restores an explicit empty value…” |
| A stale step is refused, discarded with a notice naming the key, and does not block the steps below; redo passes over it too. Other errors keep the step. | `runHistory`/`runStep`; refusals are the `catalog` and `unsafe_patch` codes or a move conflict; the notice shows in the editor bar | “refuses a stale undo…”, “keeps a step whose write failed for another reason” |
| A transition batch is one step. | `PropertyInspector.tsx::recordApp`; one `restore` call per step | “treats a transition batch as one step”; `PropertyInspector.test.tsx` “records an app transition batch as one step…” |
| A step with both parts is undone whole, app part first; a promote or demote is undone by the reverse journaled move, and its text arrives only if the move succeeded. | `EditorSession.moveProperty`, `runMoveStep`, `runMove` (draft saved first, buffers read-only during the move, its own write absorbed outside history so the steps below keep their positions) | “undoes a promote whole through the reverse move…”, “refuses the reverse move when the destination changed…”; `PropertyInspector.test.tsx` “runs a demote through the open note's session…” |
| An interrupted reverse move leaves both copies, reported as the existing conflict, and a rerun finishes it. | Same journaled `move_property_value` path | `session::tests::interrupted_property_move_is_reported_and_retry_retires_source`; `promote_and_demote_use_the_shared_journaled_move_path` |
| Outside catalog events do not clear history; CLI Markdown patches still do. A note with no session has no history. | Staleness is found by the head check at undo time; `resetState` clears steps; the record panel offers the inspector only with a session | “clears history, app steps included, when a CLI patch lands” |
