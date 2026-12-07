# Notes App Implementation Roadmap

Revision 3. This document is self-contained: it merges the staged plan, the review fixes, the items dropped from revision 2, and the full feature list (Live Preview decorations, live mirrors, link healing, themes and native shell, semantic styling, workspace modes, metadata inheritance, typed schemas). Terms are defined in Appendix D. Choices made while merging are tagged **(D#)** and collected in section 11 for confirmation.

## 1. Summary

Markdown is the portable source of note content. App-owned durable state lives in `.notes-app/`. SQLite is a rebuildable index kept outside the vault.

The product keeps the full vision but is built in stages. Milestone 1 (Stages 1–2) makes transfer, identity, metadata, and revision-checked editing dependable. Stage 3 adds typed queries and formulas. Stage 4 adds CodeMirror sessions and live mirrors, gated by a synchronization spike. Everything else is an independent workstream (W1–W7) with its own exit criteria.

Start from the existing uncommitted work and preserve it: a single SQLite writer thread, parallel note parsing, a separate read-only index connection, and a virtualized file tree. Do not rebuild the stale single-mutex/Electron architecture described in earlier notes. The 100k-note, 10k-node, and 120 fps figures are profiling ideas, not release requirements.

Recommended order (adjustable): Stage 0 → Milestone 1 (Stages 1–2) → Stage 3 in parallel with W2a (tokens and layers) → Stage 4 (spike gate) → W1 → W5 → W4 → W3 → W2b → W6 → W7.

## 2. Architecture invariants

1. **Markdown** holds portable content, authored `^block-id` anchors, and portable properties (YAML frontmatter and `key:: value`).
2. **`.notes-app/`** holds schemas, the catalog (immutable events), materialization markers, rules, themes, named workspace modes, and Yrs logs. There is no `.vault/` directory (D2).
3. **SQLite** is derived, per user, outside the vault, and deletable. Block IDs are minted in the catalog and projected into the `blocks` table, so deleting or rebuilding the index never changes an ID (D1).
4. **Parser roles.** Comrak is the only Markdown parser for core and indexing. The same Comrak version and options may also be compiled to WASM for synchronous edit validation in the editor (Stage 4). `@lezer/markdown` is for editor presentation and decorations only; its tree never supplies indexed ranges.
5. **Rust owns** block IDs, structure, byte ranges, schema validation, formulas, and patching. The renderer never sends SQL or formula text for execution.
6. **One offset helper.** All UTF-16 ↔ UTF-8 conversion goes through `SourceOffsetMap` at the session/core boundary. No UI or feature module does its own byte or code-unit arithmetic.
7. **Never silently merge or overwrite.** Stale revisions conflict. A limit breach yields a diagnostic, never a partial result.
8. **Progressive enhancement.** Native materials, CSS `@scope`, anchor positioning, scoped view transitions, and WebGPU are enhancements. Correctness and readability never depend on them.
9. **Synced vs device-local.** Synced: vault files, `.notes-app/`. Device-local (per-user app data, never in the vault): device ID and counters, the link-rewrite journal, the SQLite index, and current window geometry, zoom, and open panes.

## 3. Stage 0 — Baseline

- Audit the uncommitted work and commit a baseline with characterization tests for the writer thread, parallel parsing, the read-only index connection, and the virtualized file tree.
- Record which editor the app ships today. Milestone 1 stays on it (D22).

## 4. Milestone 1, Stage 1 — App data, identity, and transfer

### 4.1 Layout

```text
<vault>/
  *.md                              portable content
  .obsidian/                        preserved byte-for-byte, never indexed or modified
  .notes-app/
    schemas/<schema-id>.schema.json     hand-editable working copies
    schemas/.versions/<hash>.json       immutable version blobs
    catalog/<device-id>/<sequence>.json immutable events
    catalog/<device-id>/checkpoint-<clock-hash>.json
    materializations/                   collaboration markers (W7)
    yrs/                                append-only update logs (W7)
    rules/*.toml                        visual rules (W3)
    themes/*.tokens.json, bindings.json theme tokens and folder bindings (W2)
    modes/*.json                        named workspace modes (W1)

per-user app data (not synced):
  device.json            device ID, last_sequence, local_counter
  index/<vault-id>.sqlite
  journal/               link-rewrite journal
  workspace-state.json   current panes, window geometry, zoom
```

### 4.2 Catalog events

- One immutable JSON file per event: `{format_version, device_id, sequence, lamport, kind, entity, payload}`. Kinds: `device.register`, `device.retire`, `device.ack`, `identity.mint`, `identity.transition`, `alias.add`, `property.set`, `property.resolve`, `schema.version`, `schema.resolve`, `mode.save`, `mode.delete`.
- The device ID and counters live outside the synced vault. Local event creation is serialized with the per-vault writer lock.
- Readers apply only the contiguous sequence prefix of each device. A gap shows "sync incomplete" and is retried; later events are held back, never applied out of order.
- **Restore detection.** If the catalog holds events from this device ID with a sequence above the local `last_sequence`, the device was restored from a backup. It registers under a new device ID and retires the old one, so sequence numbers and `(device_id, counter)` IDs are never reused.

### 4.3 App-only property values

- App-only property values are catalog events.
- A save carries an `app_revision`: the set of head event IDs for that `(entity_id, key)` pair, not a vault-global value. A mismatch returns a conflict.
- Concurrent heads are all preserved. The current value is the head with the greatest `(lamport, device_id)`. The conflict stays visible until a `property.resolve` event cites every competing head.

### 4.4 Checkpoints, pruning, and device lifecycle

- Each device checkpoints its catalog after **1,000 events or 16 MiB**, whichever comes first. One save emits one batched `identity.transition` event, so identity churn does not inflate the count.
- A checkpoint holds the resolved state, unresolved conflicts (including their head IDs, so resolutions can still cite pruned heads), the alias graph, and a vector clock. Checkpoints are ordered by vector-clock dominance, never wall time. Incomparable checkpoints are both kept and merged by the loader.
- A returning device loads the newest checkpoint before publishing new events.
- Covered event files are pruned only after every registered, non-retired device has published `device.ack` for that checkpoint.
- **Retirement.** Any device can retire another after confirmation. Retired devices no longer block pruning. A retired device that returns registers under a new ID, loads the newest checkpoint, and writes its unpublished events to a conflict report instead of publishing them.

### 4.5 Block identity

- Generated IDs are `(device_id, local_counter)`, unique across devices. They are internal and never written to Markdown (D4).
- Each ID carries a **position-independent fingerprint**: vault-relative note path, normalized heading path, Comrak node kind, normalized content hash, and occurrence rank among identical fingerprints. Text is normalized to LF line endings and NFC. Authored block anchors are excluded.
- App edits and moves preserve IDs with explicit `identity.transition` events.
- **Aliasing.** Two IDs are aliased only when their fingerprints match and identify one block in each relevant index revision, or when an identity-transition event proves the relationship. If several candidates remain, keep the IDs separate and report ambiguity. Alias edges are immutable; resolution uses their transitive closure. References are never rewritten once and forgotten.
- **External edits** cannot emit transitions. Reconciliation matches by exact fingerprint. On failure the old ID is reported as orphaned with a candidate list, and a user-confirmed relink emits a transition. The app never guesses.
- **External moves** between notes are detected as probable moves (an authored anchor or content hash gone from note A and present exactly once in note B) and offered for confirmation. They are not healed automatically (D19).
- Headings carry no authored anchors. In Markdown they are addressed by heading path; the app addresses them by generated ID (D18).

### 4.6 Transfer

- **Import.** The source vault is opened read-only and never modified. Every copied file is verified with BLAKE3 against the source. Unknown files and `.obsidian` are preserved byte-for-byte. Hidden files outside `.obsidian` are copied but not indexed. Symlinks are never followed and are recorded as skipped. A name collision never overwrites: the new file gets a suffix such as ` (imported 2)`. The final report lists copied, skipped (with reason), renamed, and mismatched files.
- **Obsidian export** contains Markdown and authored anchors only. `.notes-app/` is omitted by default.
- **Workspace backup** includes `.notes-app/` with separate options for schemas, catalog and modes, themes and rules, and Yrs logs. It writes a BLAKE3 manifest and verifies the result after writing.

### 4.7 Watching

- Watch these paths explicitly: `.notes-app/schemas`, `catalog`, `rules`, `themes`, `modes`, `materializations`, `yrs`. Keep ignoring all other hidden paths. `.obsidian` is preserved but not indexed.
- The app's own writes are recognized by write tokens (Appendix D) and are not treated as external edits.

## 5. Milestone 1, Stage 2 — Metadata and revision-checked editing

### 5.1 Extraction and scopes

- **One typed table.** File, heading, block, and inline-span properties normalize into one `properties` table (Appendix A). Each row records its origin: `frontmatter`, `line` (`key:: value`), `span` (`[key:: value]` or `(key:: value)`), or `catalog` (app-only). Value types: text, number, boolean, date, datetime, link, enum, list. Rows carry the UTF-8 byte span of the value.
- **Scope tree.** The scopes are the file root and the blocks. Headings are blocks that nest by level. Other blocks hang off the nearest heading or parent list item through `parent_id`. YAML belongs to the file root. A property belongs to the block that contains it. A paragraph made only of `key:: value` lines directly after a heading attaches to that heading (D11).
- **Inline spans are not a scope.** They belong to their containing block and keep their own byte span for patching (D11).
- **Duplicates.** The same key twice in one scope (duplicate YAML keys, repeated line or span keys in one block) produces a diagnostic, marks the rows as conflicts, and yields no effective value. A conflicted scope blocks inheritance rather than falling through to a parent value (D12). YAML plus an inline value for the same key is inheritance, not a duplicate. Separate blocks are separate scopes.
- **Inheritance.** Resolve from the block up its `parent_id` chain to the file root; nearest scope wins. Lists union only where the schema says `merge: union`. Example: `project:: [[Apollo]]` on a file or heading reaches every nested task in live queries without cluttering each line.
- **Storage authority.** A schema field declares `storage: markdown` or `storage: app`. If the same field is found in both stores, report a conflict instead of shadowing or merging. A field with no schema is Markdown-backed. App-only storage requires a schema declaration.
- **Effective-property responses** include value, type, source (block or file), inheritance depth, origin, and diagnostics.
- **Tasks** are list items with a `[ ]`-style status character. Default: `x` or `X` is complete; every other status is incomplete. The status map is configurable, and statuses such as cancelled can be excluded from the denominator (D15).

### 5.2 Typed schemas

- Schemas are local JSON Schema documents (a draft 2020-12 subset) with `x-notes` annotations: `storage`, `merge`, `widget`, `mirror`, `formula`. An example is in Appendix B.
- **Matching order (D10):** exact `type` match; then tag schemas sorted by normalized tag and schema ID; then folder globs (more literal path segments, then fewer wildcards, then schema ID). Distinct fields compose. For a field defined by several schemas, the first match wins and a diagnostic names the others. Required fields union across matches.
- **Versions.** The working file in `.notes-app/schemas/` is what users edit. Each observed content hash becomes a `schema.version` event with parent hashes, and the content is stored as an immutable blob in `.versions/`. A hand edit on a device creates a version whose parent is that device's last known head.
- **Concurrent heads.** The active schema is the lexicographically smallest content hash among known leaf heads. All branches are preserved, and the conflict and active hash are shown. A resolving version cites every head. If sync leaves the working file different from the active blob, show a diagnostic with "adopt active" and "keep mine" (the latter is a resolution).
- **Validation.** Rust validates during indexing and emits inline diagnostics with source spans. Validation never blocks saves.

### 5.3 Property controls

- Typed inspector controls: enum dropdown, date picker, number (with schema ranges, for example `rating: 1..5`), rating, list editor, and a fuzzy note-link selector for `link[]` fields.
- The inspector shows inherited values with their source and depth, plus an "override here" action that writes at the current scope.
- Kanban status pills and similar controls use the same patch path.

### 5.4 SourceOffsetMap

- One revision-scoped mapping between CodeMirror positions (UTF-16 code units in an LF-normalized document) and Rust source spans (UTF-8 byte offsets). It is built from the exact bytes of the source revision. It rejects offsets that are not character boundaries or that fall inside a CRLF pair.
- A per-line terminator table (LF, CRLF, CR) handles uniform and mixed line endings. Edits preserve the terminators of untouched lines. Newly inserted line breaks use the file's dominant ending (LF on a tie). **Normalize line endings to LF** stays available as an explicit, revision-checked action (D13).
- A UTF-8 BOM is recorded: the editor document excludes it, byte spans include it, and saves preserve it. Invalid UTF-8 opens read-only with a diagnostic and is never decoded lossily.
- Rust-derived spans plus the Markdown file revision are required for portable property and block patches. App-only changes use their own `app_revision`.

### 5.5 Lossless patching

- Patch kinds: `property.value`, `property.add`, `property.remove`, and `task.toggle` (the status character only).
- A patch replaces only the target value bytes. YAML comments, key order, spacing, blank lines, and unrelated prose are untouched. If the existing formatting cannot be patched safely, reject with an explanation instead of rewriting surrounding text.
- A patch names a stable ID and the expected revision; Rust resolves the byte span from the current index. A stale revision surfaces as a conflict.
- In Milestone 1, property controls on a note with unsaved editor text are disabled with a "Save first" hint. They never patch underneath the editor. In Stage 4, inspector edits become session transactions (D22).

### 5.6 Make portable

- **Make portable** writes a deterministic anchor and accepts no custom name. The anchor is 8 lowercase base32 characters (`a-z2-7`) derived from BLAKE3 of the block fingerprint. Devices with the same fingerprint produce the same anchor.
- **Collisions.** If the derived anchor already exists on a different block in the note, re-derive with an incrementing collision counter in the hash input until unique.
- **Placement.** For paragraphs, list items, and tasks, append ` ^id` to the block's last line. For quotes, callouts, tables, and code fences, put `^id` on its own line after the block, separated by blank lines. Headings cannot carry anchors (D18).
- **Commit protocol.** The revision-checked Markdown write is the commit point. After it succeeds, append the alias event. If the patch fails its revision check, write no alias.
- **Recovery.** On startup or indexing, recover a missing alias event by recomputing the derived anchor for each known block fingerprint in the note and matching it to an unlinked authored anchor. If the block changed in the meantime, the anchor stays a plain authored anchor and the unlinked alias is reported.
- Embedding a block writes (or reuses) its anchor as part of the embed insertion (D4).

### 5.7 Block moves and link healing

- **Move operation.** Dragging a block to another note (or "Move block to…") carries its `^block-id` anchor with it. The core:
  1. plans the move and lists every referrer of `[[Src#^id]]` and `![[Src#^id]]`;
  2. records intent in the local journal with the expected revision of the source, destination, and each referrer;
  3. writes the destination with the block and its anchor (**the commit point**);
  4. rewrites referrers with revision-checked writes;
  5. removes the block from the source;
  6. appends the owner-change `identity.transition` event and clears the journal.
- **Crash recovery** rolls forward from the journal. If a revision changed since planning, the move is shown as incomplete. Data is never lost: the worst case is a block present in both notes. A failure before the commit point changes nothing.
- **Resolution.** The index updates the block's `file_id` as soon as the destination write is indexed, so every reference by ID resolves to the new note immediately (see `block_resolution` in Appendix A). The referrer rewrite then makes the Markdown correct for other tools. Blocks without an authored anchor have no Markdown references to rewrite.

## 6. Stage 3 — Typed queries, formulas, and relations

- **Expression language.** Formulas use a bounded expression syntax, never SQL (D3). They compile to parameterized SQLite over the derived views in Appendix A. Schema-provided SQL is never executed. The renderer sends typed filters and formula IDs, never SQL.
- **Grammar.**
  - Literals, `property("key")`, `backlink_count`, `in_degree`, arithmetic, comparisons, boolean operators, parentheses.
  - Functions: `min`, `max`, `coalesce` (first non-null), lazy `if(condition, then, else)` (boolean condition, compatible branch types), `today()`, and `days_between(a, b)` for dates (D21).
  - Collections: `count(structural_children where expr)`, `count(relational_children where expr)`, `count(tasks where expr)`, plus `structural_child_count`, `relational_child_count`, `task_count`, `completed_task_count`, and `task_progress`.
- **Collections.** `structural_children` are child blocks in the same note. `relational_children` are notes whose `parent` relation points at the current note. Inside a filter, `property("key")` reads the candidate's effective properties: block properties for structural children, note properties for relational children, task properties for tasks. At note scope, `tasks` means all tasks in the note; at block scope, tasks in that block's subtree.
- **Metrics.** `backlink_count` is the number of unique other notes with prose links or embeds to the note; self-links are excluded (D20). `in_degree` counts incoming typed relation-property edges. `task_progress` is completed divided by counted tasks and returns `null` when there are none. That empty-rollup diagnostic is `info` severity and hidden by default, so large tables are not flooded.
- **Null and errors.** Missing values propagate as `null`; filters keep only `true`. Non-numeric arithmetic or `min`/`max` operands, incompatible types, and division by zero return `null` with a diagnostic.
- **Cycles.** Detect recursive evaluation with an `(entity_id, property_key)` stack, where the entity is a note or a block. A block-level rollup over child blocks of the same key is not a cycle.
- **Limits.** 4,096-byte expression, 128 AST nodes, depth 16, four nested collection filters. The 10,000-row limit is the maximum number of candidate rows a single filter may scan for one result cell. Exceeding it makes that cell `null` with a diagnostic; it is never a partial value. Queries stream and are not capped by this limit. Whole-query limits are set after profiling (D14).
- **Relation mirrors.** A schema field can declare `mirror: "children"`. Note A with `parent:: [[System Architecture]]` makes `System Architecture` expose a virtual `children` property. Formulas reach the `parent` mirror as `relational_children`. Writing the reciprocal link into Markdown frontmatter requires an explicit edit.
- **Rollups and views.** Virtual rollups (`task_progress`, `backlink_count`) and mirrors are SQLite views and compiled formulas (Appendix A). They never touch the `.md` file.
- **Typed Host APIs.** Tauri exposes typed commands and events; SolidJS uses generated bindings. Effective-property responses carry value, type, source, depth, and diagnostics. Live-query subscriptions accept typed filters and formula IDs and return row deltas.

## 7. Stage 4 — CodeMirror sessions, live mirrors, and Live Preview

### 7.1 Spike (gate)

Before building the rest of the stage, prototype two views of one note, one block slice, one nested cross-note embed, and the slice-split validation. Continue only when:

- changes and saves converge;
- selections remain usable;
- shared undo works;
- external changes follow the conflict rules in 7.6;
- the slice-split check meets its latency target (measure the WASM validator and the IPC alternative; D16).

### 7.2 Sessions

- CodeMirror 6 with `@lezer/markdown` is the editor engine for note panes, transclusions, and later the canvas editor. Markdown text stays the document source.
- **One canonical source session per note**, keyed by canonical vault and note identity. The session owns the revision, the ChangeSet stream, and shared undo/redo history. Each pane or embed has its own `EditorView` state; selection and viewport are per view.
- The outer editor binds to its host note's session. Each transclusion binds to the target note's session, including nested ones. Edits inside Note B's embed in Note A save Note B only, with Note B's own revision and atomic save.
- Sessions emit ChangeSets tagged with source note and origin, so a Yrs source can replace the session source later (W7).
- **Live parse.** The core keeps a `LiveDoc` per open session, fed by the ChangeSet stream through `SourceOffsetMap`, and reparses with Comrak. It returns live block ranges tagged with the session revision; the UI discards stale responses. The SQLite index stays derived from saved files.

### 7.3 Live mirrors and block embeds

- Any paragraph, task, or section can be embedded in any number of notes. Editing any copy updates the source `.md` file and every other open mirror. Checking off a task in a daily note or project dashboard patches the source file and streams the change to every other open pane that shows that block.
- **Syntax.** Cross-note embeds are written `![[Note#^block-id]]`. `![[#^block-id]]` is the same-note form, as in Obsidian. Inserting an embed writes or reuses the portable anchor in the target note (D4). Headings embed as sections.
- **Binding.** Resolve a block embed by block ID through the alias chain, then render its slice against the target note's full-document session. Map child ChangeSet positions into the full document. Keep slice bounds mapped through edits elsewhere and recompute them from the live parse after edits and moves. If the target moves or disappears, resolve it again by ID. Missing or ambiguous targets are read-only and show a message; no edit is applied at stale offsets.
- **Split rejection.** Reject an edit that would split a single-block slice into several structural blocks. Explain how to open the source note or convert to the containing section embed. Splitting from the source note is allowed. The check parses the post-edit slice text with the same Comrak build compiled to WASM (default; the spike decides, D16). Authoritative ranges still come from the core after the live parse.
- **Mounting.** Mirrors mount an editor only while in or near the viewport and render static output otherwise (D7). The count of mirrors is not limited.

### 7.4 Cycles

Pass a path-scoped `Set<CanonicalNoteId>` down embed rendering. On re-entry (a note or block that would recurse), show a cycle placeholder instead of mounting another editor. Sibling embeds get independent ancestor sets.

### 7.5 Live Preview decorations

- The editor does not re-render the document while typing. It keeps the incremental `@lezer/markdown` syntax tree and applies view-only `Decoration.replace` ranges that hide Markdown markers (`**`, `#`, `[[`, `]]`, and similar) on lines not touched by any selection range (D6).
- Line-level styling (heading size, list indent) applies whether or not the cursor is on the line. Only marker visibility toggles with the cursor, so line heights do not shift when the cursor enters or leaves a line.
- Decorations never change the stored document; text stays byte-for-byte as written, and copying yields raw Markdown.
- Decorations rebuild only for changed ranges in the visible viewport. During IME composition, the composing line's decorations do not change.
- Block ranges stay Rust-authoritative; Lezer ranges are never used for indexing or patching.

### 7.6 External changes and undo

- A session is **clean** when it has no edits since its last successful save (pending autosave counts as dirty). Clean sessions reload after an external change. Dirty sessions keep their draft and show a conflict. Nothing is silently merged or overwritten. The app's own writes are recognized by write tokens.
- Inspector and task edits on an open note are session transactions and enter undo history.
- CLI patches to a clean open note are revision-checked, apply to all views without entering history, and clear that session's undo history.
- Remote Yrs updates apply with `addToHistory: false` and a remote-origin annotation that prevents echo to Yrs.

## 8. Workstreams

Each workstream has its own exit criteria. They start after the stage they depend on and can overlap.

### W1 — Workspace and interactions

- **Recursive splits.** Every Dockview leaf is a pane. Splits nest horizontally and vertically and are governed by relative weights, not pixel coordinates. Saved layouts store normalized weights and re-apply them on restore and resize. A short spike confirms Dockview can be driven by weights or needs a thin wrapper.
- **Named workspace modes.** A mode saves the Dockview split tree (as weights), collapsed sidebar states, zoom level, and the active theme. A single hotkey switches modes. Modes: **Focus** (all chrome hidden, a centered 65ch editor), **Research**, **Triage**, and **Synthesis** (three columns: Whiteboard, Live Query, Backlinks; the Whiteboard slot is a placeholder until W6). Named modes sync through `mode.save` events; current panes, zoom, and window geometry stay device-local (D8).
- **Zero-reflow transitions.** Pane collapses and mode switches run as scoped view transitions: call `element.startViewTransition()` on the workspace root and set `view-transition-scope: all` on repeated component containers. This is not Baseline, so feature-detect and fall back to an instant swap. Honor reduced motion.
- **Anchor positioning.** Floating `[[` menus, slash menus, hover previews, and block toolbars use CSS anchor positioning (`position-anchor`, `position-area`, `position-try-fallbacks`) so they flip and track targets without JavaScript resize loops. The feature is Baseline since January 2026 in current browsers, but embedded webviews can lag, so feature-detect with `CSS.supports` and fall back to a helper that reads the anchor rectangle once per open. Prefer the native Popover API for top-layer and light-dismiss behavior.
- **Interactions.** Command palette in a modal `<dialog>`. `[[`, `/`, and block-ID autocomplete popovers with full keyboard navigation. Hover link previews. Drag-and-drop ghosts for blocks and tabs; dropping a block on a note triggers a block move (5.7) or an embed insertion (7.3). Completion lists come from the core and carry canonical IDs.
- **Virtualized trees and tables.** The file explorer, backlink tree, and query tables reuse TanStack Virtual: a scrollable outer element, an inner spacer sized to the total virtual height, and rows positioned with `transform: translate3d(0, y, 0)`. The DOM holds only the viewport plus overscan (about 40 rows at typical heights) regardless of total rows. This is an acceptance property, not a tuned constant (D5). Keyboard navigation and focus survive row recycling, with ARIA row semantics.
- **Exit:** layouts and modes restore correctly after resize and restart; interactions target the intended note or block; DOM row counts stay bounded on a large synthetic list; overlays position correctly both with and without anchor-positioning support.

### W2 — Themes, tokens, and native shell

**W2a — Tokens and layers (early and small; lands before Stage 3 UI work)**

- Declare the cascade once, first: `@layer reset, tokens, shell, editor, plugin, user-override;`. User customizations then override core components predictably without `!important`.
- Semantic tokens live at `:root`: `--surface-base`, `--surface-elevated`, `--surface-overlay`, `--border-subtle`, `--text-primary`, `--text-secondary`, `--accent`, `--accent-contrast`, `--focus-ring`, `--density-scale`. A theme switch or density change swaps one class or attribute on `:root` and cascades without per-element JavaScript style writes.
- CodeMirror injects its built-in styles unlayered, so they beat layered rules. Style the editor through custom properties consumed by a CodeMirror theme extension and through our own class names, not by selectors on CodeMirror's built-in classes (D23; confirm in the spike).

**W2b — Themes, scopes, and native shell**

- **Token files.** Themes are DTCG JSON (Design Tokens format 2025.10, stable since October 2025) with colors in the `oklch` color space. Light and dark variants use paired token sets or the DTCG resolver module. Palette synthesis generates ramps from a few seed colors in OKLCH, so authors do not hand-write hundreds of hex values. At load, text/surface pairs below WCAG AA contrast (4.5:1 for body text) are auto-adjusted in lightness or rejected with a diagnostic (D24). Variable-font controls expose weight, width, and optical-size axes.
- **Per-pane and per-folder scopes.** Each Dockview leaf renders a `.pane-root` with `data-theme`. Generated rules look like `@scope (.pane-root[data-theme="terminal-dark"]) to (.nested-transclusion) { … }`, so a warm paper-styled journal pane can sit beside a high-contrast monospace code note in one window. Users choose a theme with a frontmatter property (`theme: editorial-serif`) or a folder glob in `.notes-app/themes/bindings.json`. Resolution order: frontmatter, folder, app default.
- **Stopping at transclusions.** Custom properties inherit across an `@scope` boundary, so scoping selectors is not enough: every `.pane-root`, including nested transclusion roots, redeclares the full token set from its own resolved theme. A nested embed uses the target note's theme, never the host pane's (D17).
- **No-`@scope` fallback.** For engines without `@scope` (some WebKitGTK builds), compile rules to explicit per-pane `[data-scope-id="…"]` selectors on semantic components. Each nested embed gets its own scope ID. Themes never depend on unrestricted descendant selectors.
- **Theme studio.** Live token editing, an OKLCH picker, a contrast report, variable-font sliders, and scope preview. Scoped user overrides are saved into the `user-override` layer.
- **Selective material translucency.** Use Tauri's window APIs for macOS vibrancy (NSVisualEffectView) and Windows 11 Mica or Acrylic on the outer window. Pair them with semi-transparent OKLCH tokens, for example `oklch(0.18 0.01 255 / 75%)`, for navigation sidebars and titlebars. The active editor surface stays opaque for text sharpness. If an effect is unsupported, disabled, or the OS requests reduced transparency, fall back to opaque tokens.
- **OS accent and window-control syncing.** Query the live OS accent color and native titlebar button order and side. Support Windows 11 Snap Layouts on a custom maximize button and Linux GTK/KDE button layouts. React live to OS appearance changes (light/dark, accent, contrast, reduced transparency). Platform adapters in Rust sit behind one trait and report capabilities; the UI reads them as tokens and attributes. A platform spike confirms the concrete APIs on each OS before work starts.
- **Exit:** nested panes are styled correctly with and without native `@scope`; theme and density switches need no per-element JavaScript; material fallbacks stay opaque and readable; contrast validation is enforced; OS adaptation is verified on each supported OS.

### W3 — Semantic styling and view morphing

- **Rules engine.** Declarative rules live in `.notes-app/rules/*.toml` (Appendix B), loaded in filename order. Conditions use the Stage 3 expression grammar over indexed properties, tags, and link metrics, for example `due_date < today()` or `in_degree > 15`. Never SQL.
- **Conditional attributes.** A matching rule injects vetted `data-*` attributes (`data-priority="high"`, `data-stale="true"`) onto rendered blocks, Kanban cards, and PixiJS graph nodes. Attribute names must be declared in the rule file and start with `data-`. Values are literals from the rule and are never interpolated from note text. CSS in the `user-override` layer, or the canvas style table, maps attributes to visuals. Updates arrive through live-query row deltas. Rules that use `today()` refresh at local midnight.
- **Structural block morphing.** A property on a parent heading, `view:: columns`, `view:: timeline`, or `view:: callout-grid`, changes how its child list items render, without changing the Markdown. Approach (D9): the morph renders the child list as a block widget made of editable slice views of the same note's session (reusing 7.3), so text cannot diverge from the source. Moving the cursor into the region, or toggling "show source", reveals the plain list. Unknown `view::` values render as a plain list with an info diagnostic.
- **Exit:** the same data yields the same attributes in DOM and canvas; morph views edit through the shared session and survive external changes; the underlying Markdown is unchanged in every case.

### W4 — Extension runtime and declarative slots

- **Runtime first.** The Wasmtime runtime ships before any extension UI. Capabilities are declared in a manifest, approved by the user, and default-deny. Resource limits cover memory, CPU time (fuel), and host-call rate. Plugins have no raw filesystem, SQL, DOM, or shared JavaScript heap. They reach notes, search, typed properties, and typed events only through capability-granted Host APIs.
- **Declarative slots.** The host provides dedicated containers in the left and right sidebars, the bottom status bar, and the modal layer (also used by core features for custom modals). Plugins send typed messages; the host renders only vetted SolidJS primitives: inputs, trees, buttons, and charts. Slots have host-owned size limits, so plugins cannot leak DOM nodes or break layout responsiveness.
- **Exit:** denied access fails closed; plugin UI cannot break host layout; runaway plugins are terminated by resource limits.

### W5 — CLI and headless tools

- Extend the existing read-only CLI with typed metadata queries and safe edits through the same Host APIs. No SQL.
- Use local, OS-user-scoped IPC with typed Host messages.
- **App running.** The CLI delegates to the app. If the target note is dirty, reject with `session_dirty` and change nothing. For a clean open note, serialize after pending saves, apply a revision-checked non-history patch to all views, and clear that session's undo history.
- **App closed.** Mutations take an exclusive per-vault OS lock and use the shared per-user index. If IPC is unavailable but the lock is held, return `index_busy`. Read-only queries use read-only SQLite connections and a shared lock, so parallel scripts do not block each other. One-shot commands never start another watcher.
- Bulk mutations are atomic per note: a dirty or stale note is skipped and reported, and the command exits non-zero.
- **Exit:** the app and CLI cannot create competing writers or duplicate indexing.

### W6 — Canvas, graph, and whiteboard

- PixiJS panes for the graph and whiteboard, each with one canvas and one floating CodeMirror 6 editor that uses the same extensions and session model as note panes. WebGPU when available, WebGL fallback. Canvas coordinates may use binary IPC; ordinary UI data stays typed. W3 rules bind to canvas styles through the same attribute-to-style table.
- **Exit:** graph selection and navigation resolve to the same canonical notes and blocks as the editor; the fallback renders correctly; the floating editor edits through sessions.

### W7 — Yrs collaboration and optional peer-to-peer

- Without collaboration, Markdown is the source of truth. Collaboration uses append-only Yrs update logs in `.notes-app/yrs/` that travel through the user's existing file-sync provider. No hosted sync service by default; direct peer collaboration is opt-in.
- When collaboration is enabled, Yrs state is authoritative and Markdown is its deterministic projection. In that mode property patches, inspector edits, task toggles, and CLI edits become Yrs transactions instead of Markdown byte patches, and revision checks apply to Yrs state.
- **Materialization.** Any device may materialize after its local Yrs state and observed incoming sync files have been quiet for five seconds; this is local observed quiescence, not a global lock. Before writing, write a content-hash-addressed marker holding the Yrs state vector and the Markdown hash. Identical hashes are no-ops. Materialization overwrites a Markdown file only when its current hash matches a known marker. Marked stale projections and provider conflict copies are not external edits: wait for Yrs updates and regenerate from the merged state. A file matching no marker is an unmarked external edit; it is preserved and needs an explicit import into Yrs.
- Yrs logs checkpoint on the same pattern as the catalog: a merged-state checkpoint, pruned only after every active device acknowledges it.
- Block identity across remote updates: the receiving device reconciles by fingerprint using the external-edit rules; the author's `identity.transition` events arrive through the catalog.
- Remote updates apply to CodeMirror with `addToHistory: false` and a remote-origin annotation.
- **Exit:** offline edits converge; multiple devices can safely materialize the same state; external Markdown edits are never overwritten.

## 9. Interfaces and data flow

- Core owns parsing, schema validation, block identity reconciliation, property patching, formulas, and transfer verification. Tauri exposes typed commands and events; SolidJS uses generated bindings.
- Distinct types for Markdown revision and app revision. Property and block edits name stable IDs and the expected revision; Rust resolves byte spans from the current index.
- Typed schema and property read/save requests. Effective-property responses carry value, type, source, depth, origin, and diagnostics.
- Session ChangeSets carry source note and origin. Every mounted editor view carries its owning session identity; revision checks and save events are scoped to that note.
- Live-query subscriptions accept typed filters and formula IDs and return row deltas. They never accept raw SQL.
- Typed local IPC messages for the CLI; typed capability-scoped Host APIs for plugins.
- Canvas coordinates may use binary IPC. All other UI data stays typed.
- The renderer receives no SQL or formula-execution capability.

## 10. Test plan

**Transfer and safety**
- Source vault unchanged after import and after export; BLAKE3 verification, including an injected corruption.
- Hidden files, `.obsidian` preservation, symlinks (skipped and never followed, including loops and links leaving the vault), no-overwrite naming including case-insensitive filesystems.
- Atomic block moves with a crash injected at every journal step; link healing for referrers, in-app resolution before rewrite, and external referrers.

**Identity and catalog**
- ID minting on separate devices; stable fingerprints after unrelated line shifts; matching after content edits with identity-transition events; duplicate fingerprints; transitive aliases; moves; duplicate authored anchors.
- Concurrent Make portable recovery; anchor collisions; placement per node kind.
- App-property revision conflicts scoped per `(entity, key)`; deterministic current value; resolution events.
- Checkpoints at 1,000 events and 16 MiB; acknowledgements, pruning, retired devices, returning devices; restore-from-backup detection; sequence gaps; watcher write tokens.

**Metadata and schema**
- YAML and inline values; nested scopes; heading property paragraphs; inheritance precedence; duplicate keys blocking inheritance; list union; storage-authority conflicts.
- Schema precedence (type, tag, folder), glob specificity, same-key diagnostics; concurrent schema branches, tie-break, resolution, working-file mismatch.
- Diagnostics never block saves.
- The Appendix A harness (inheritance depth, conflicts, union, rollups, link metrics, alias resolution after a move, cycle guard) runs as a regression test.

**Offsets and patching**
- ASCII, BMP, supplementary characters, CRLF, CR, LF, mixed endings, BOM, invalid UTF-8; rejection of non-boundary offsets; round-trip conversion with no drift.
- Byte-span edits preserving YAML comments, ordering, spacing, blank lines, and prose; task toggles; stale revisions.
- Comrak/Lezer disagreement cases (lazy list continuation, tables, nested lists); parity between native and WASM Comrak builds.

**Formulas**
- Scopes for structural children, relational children, and tasks; `coalesce` and `if`; null and type errors; division by zero; `today()` and `days_between`.
- Cycles, including a block rollup over same-key child blocks; limits and the per-cell scan budget; empty-rollup info severity; self-link exclusion in `backlink_count`; relation mirrors and `children`; live-query deltas.

**Editor and live mirrors**
- Cursor-reveal decorations preserve Markdown, keep line heights stable, and leave IME composition alone.
- Host edits save Note A; transclusion edits save Note B only; nested embeds route to their own sessions; cycle placeholders for A→B→A and self-embeds; sibling embeds stay independent.
- Slice mapping for edits before, inside, and after the target range, multiline and Unicode content, and a target moving or disappearing while a slice is open; split rejection.
- Shared undo, per-view selection, clean reload, dirty conflict.
- Ten mirrors of one block converge; viewport-bounded mounting; checking off a task from a dashboard updates the source file and every open pane.

**UI and interaction**
- Property controls (enum, date, number, rating, list, note link) and inherited-value display; workspace save/restore and modes; bounded virtualized DOM rows; keyboard popovers; `<dialog>` palette focus handling; drag ghosts.
- Anchor positioning and view transitions with and without support.
- Pane themes stopping at transclusions, with and without `@scope`; token redeclaration; theme contrast validation; the CodeMirror unlayered-style behavior.

**Platform**
- WebGPU/WebGL fallback; native-material fallbacks; OS accent and titlebar adaptation; reduced transparency; rejected WASM capabilities; plugin resource limits.

**Sync and collaboration**
- Yrs convergence through file sync; same and different frontiers on two devices; provider conflict copies; stale projections; unmarked external edits preserved; remote updates without undo entries or echo; Yrs checkpointing.

**CLI**
- `session_dirty`; clean-session patches; app-open IPC delegation; app-closed locking and `index_busy`; parallel read-only queries; per-note bulk atomicity.

**Stage gates**
- Generated Host bindings are current; Rust formatting, lints, and tests pass; frontend typecheck and tests pass at each stage.

## 11. Defaults and decision log

### Defaults

- All supplied capabilities stay in the eventual product. The first functional milestone is reliable transfer, identity, metadata, and revision-checked editing (Stages 1–2).
- Performance targets stay unset until representative hardware and benchmark fixtures exist.
- Initial collaboration uses the user's existing file-sync provider. Hosted sync is not a default requirement.
- The earlier note that feature 15 was empty is retired; semantic styling (W3) is feature 15.

### Decision log (confirm or change)

- **D1** The durable source of a block ID is the catalog; SQLite stores it. Your list says "persistent `block_id` in SQLite"; this keeps IDs surviving an index rebuild.
- **D2** Schemas stay in `.notes-app/schemas/`; there is no `.vault/` directory (your list says `.vault/schemas/`).
- **D3** Computed fields use the bounded expression language only. Your list allows "SQL or expression syntax"; schema SQL is never executed.
- **D4** Cross-note embeds are written `![[Note#^id]]`; `![[#^id]]` means the same note, as in Obsidian. Inserting an embed writes or reuses a portable anchor, so generated IDs never appear in Markdown.
- **D5** Virtualization uses the repo's TanStack Virtual with a bounded DOM, not a custom fixed pool of 40 nodes. Revisit if profiling shows node churn.
- **D6** Live Preview reveals markers on every line touched by a selection range (line granularity, per your list), not only inside the active span.
- **D7** Live mirrors mount editors only near the viewport. There is no limit on mirror count.
- **D8** Named modes sync; current panes, zoom, and geometry are device-local.
- **D9** Structural morphing renders editable slices of the same session. This is a proposed approach to validate in a spike.
- **D10** Schema precedence is type, then tag, then folder. This restores the original plan; revision 2 had folder before tag.
- **D11** Inline spans are not a separate scope. A heading gets properties from a property-only paragraph directly after it.
- **D12** A duplicate key in a scope blocks inheritance instead of falling through to a parent value.
- **D13** Mixed line endings are supported through a per-line terminator table, replacing revision 2's read-only mode. BOM is preserved. Invalid UTF-8 opens read-only.
- **D14** The 10,000-row limit applies per result cell. Queries stream.
- **D15** Task defaults: `x`/`X` is complete; statuses are configurable; cancelled-style statuses can leave the denominator.
- **D16** Slice-split validation uses the same Comrak build compiled to WASM by default; the Stage 4 spike decides between it and IPC with optimistic apply and revert.
- **D17** A nested transclusion uses the target note's theme, never the host pane's.
- **D18** Headings carry no authored anchors; they are addressed by heading path in Markdown.
- **D19** External moves are suggested for confirmation and never auto-healed.
- **D20** Self-links do not count toward `backlink_count`.
- **D21** The grammar gains `min`, `today()`, and `days_between` so rules like `due_date < today()` work.
- **D22** Milestone 1 ships on the current editor. Property controls are disabled while the open note has unsaved edits.
- **D23** CodeMirror is styled through custom properties and our own class names because its built-in styles are unlayered.
- **D24** Theme load enforces WCAG AA contrast on text/surface pairs.

### Open questions

- Which editor ships today (Stage 0 records it)?
- Can Dockview be driven by relative weights, or is a wrapper needed?
- Which target webviews (WKWebView versions, WebKitGTK) support `@scope`, anchor positioning, and scoped view transitions? Feature detection covers the gap, but support determines how much fallback code is needed.
- Concrete OS APIs for accent color, titlebar button order, and Snap Layouts (W2b platform spike).

## Appendix A — Reference `schema.sql`

Derived index sketch. The statements below were executed against SQLite 3.53 with sample data covering inheritance depth, duplicate-key conflicts, list union, task rollups, link metrics, relational children, alias resolution after a block move, and the ancestry cycle guard. Predicate push-down into `block_ancestry` is checked during the Stage 2 benchmark; if plans degrade at vault scale, the indexer maintains the same rows in a closure table with the same name and columns.

```sql
-- Derived, rebuildable index. Never the source of truth.
-- Reference sketch for the roadmap (Appendix A). Validated by work/test_schema.py.
PRAGMA foreign_keys = ON;

CREATE TABLE files (
  file_id       INTEGER PRIMARY KEY,
  path          TEXT NOT NULL UNIQUE,            -- vault-relative, NFC, '/' separators
  revision      INTEGER NOT NULL,                -- Markdown revision the rows below describe
  content_hash  BLOB NOT NULL,                   -- BLAKE3 of the file bytes
  line_endings  TEXT NOT NULL CHECK (line_endings IN ('lf','crlf','cr','mixed'))
);

CREATE TABLE blocks (
  block_id    TEXT PRIMARY KEY,                  -- catalog-minted '<device_id>:<counter>'
  file_id     INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  parent_id   TEXT REFERENCES blocks(block_id) DEFERRABLE INITIALLY DEFERRED,  -- NULL = child of file root
  kind        TEXT NOT NULL CHECK (kind IN
                ('heading','paragraph','list_item','task','quote','callout','table','code','other')),
  ordinal     INTEGER NOT NULL,                  -- sibling order
  anchor      TEXT,                              -- authored ^id without the caret
  byte_start  INTEGER NOT NULL,                  -- UTF-8 byte span at files.revision
  byte_end    INTEGER NOT NULL CHECK (byte_end >= byte_start)
);
CREATE UNIQUE INDEX blocks_anchor ON blocks(file_id, anchor) WHERE anchor IS NOT NULL;
CREATE INDEX blocks_parent ON blocks(parent_id);
CREATE INDEX blocks_file   ON blocks(file_id, ordinal);

-- Immutable alias edges from the catalog; the indexer maintains the transitive closure here.
CREATE TABLE block_aliases (
  alias_id      TEXT PRIMARY KEY,
  canonical_id  TEXT NOT NULL
);

-- A reference ID (generated, alias, or canonical) resolves to the block's CURRENT file.
-- Moving a block only changes blocks.file_id; every reference follows.
CREATE VIEW block_resolution AS
SELECT b.block_id AS ref_id, b.block_id, b.file_id FROM blocks b
UNION ALL
SELECT a.alias_id, b.block_id, b.file_id
  FROM block_aliases a JOIN blocks b ON b.block_id = a.canonical_id;

CREATE TABLE properties (
  property_id  INTEGER PRIMARY KEY,
  file_id      INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  block_id     TEXT REFERENCES blocks(block_id) ON DELETE CASCADE,   -- NULL = file scope
  key          TEXT NOT NULL,                    -- normalized key
  origin       TEXT NOT NULL CHECK (origin IN ('frontmatter','line','span','catalog')),
  value_type   TEXT NOT NULL CHECK (value_type IN
                 ('text','number','boolean','date','datetime','link','enum','list')),
  value_text   TEXT,
  value_num    REAL,
  value_json   TEXT CHECK (value_json IS NULL OR json_valid(value_json)),  -- lists, link targets
  span_start   INTEGER,                          -- UTF-8 byte span of the VALUE only (NULL for catalog)
  span_end     INTEGER,
  conflict     INTEGER NOT NULL DEFAULT 0 CHECK (conflict IN (0,1)),       -- 1 = duplicate in scope
  CHECK ((span_start IS NULL) = (span_end IS NULL))
);
CREATE INDEX properties_block ON properties(block_id, key);
CREATE INDEX properties_file  ON properties(file_id, key) WHERE block_id IS NULL;

-- Per-file field rules resolved from schemas by Rust (type > tag > folder).
CREATE TABLE field_rules (
  file_id     INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  key         TEXT NOT NULL,
  value_type  TEXT NOT NULL,
  merge_mode  TEXT NOT NULL DEFAULT 'nearest' CHECK (merge_mode IN ('nearest','union')),
  storage     TEXT NOT NULL DEFAULT 'markdown' CHECK (storage IN ('markdown','app')),
  schema_id   TEXT,
  PRIMARY KEY (file_id, key)
) WITHOUT ROWID;

CREATE TABLE diagnostics (
  diagnostic_id INTEGER PRIMARY KEY,
  file_id       INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  block_id      TEXT,
  property_id   INTEGER,
  code          TEXT NOT NULL,
  severity      TEXT NOT NULL CHECK (severity IN ('error','warning','info')),
  message       TEXT NOT NULL,
  span_start    INTEGER,
  span_end      INTEGER
);

-- Reference definition of ancestry (a block and every ancestor). Depth-guarded against corrupt data.
-- If query plans do not push predicates into the CTE at vault scale, the indexer maintains the same
-- rows in a closure table with the same name and columns.
CREATE VIEW block_ancestry AS
WITH RECURSIVE walk(block_id, ancestor_id, depth) AS (
  SELECT block_id, block_id, 0 FROM blocks
  UNION ALL
  SELECT w.block_id, b.parent_id, w.depth + 1
    FROM walk w JOIN blocks b ON b.block_id = w.ancestor_id
   WHERE b.parent_id IS NOT NULL AND w.depth < 256
)
SELECT block_id, ancestor_id, depth FROM walk;

-- Every property row that could apply to a target block: its own scope, each ancestor, then the file.
CREATE VIEW property_candidates AS
SELECT a.block_id AS target_id, p.key, p.property_id, a.depth AS depth
  FROM block_ancestry a JOIN properties p ON p.block_id = a.ancestor_id
UNION ALL
SELECT b.block_id, p.key, p.property_id,
       1 + (SELECT MAX(x.depth) FROM block_ancestry x WHERE x.block_id = b.block_id)
  FROM blocks b JOIN properties p ON p.file_id = b.file_id AND p.block_id IS NULL;

-- Nearest scope wins. A scope with a duplicate-key conflict yields NULL and does NOT fall through.
CREATE VIEW effective_properties AS
WITH ranked AS (
  SELECT c.target_id, c.key, c.property_id, c.depth,
         ROW_NUMBER() OVER (PARTITION BY c.target_id, c.key
                            ORDER BY c.depth, p.conflict DESC, p.property_id) AS rn
    FROM property_candidates c JOIN properties p ON p.property_id = c.property_id
)
SELECT r.target_id, r.key, p.value_type,
       CASE WHEN p.conflict = 1 THEN NULL ELSE p.value_text END AS value_text,
       CASE WHEN p.conflict = 1 THEN NULL ELSE p.value_num  END AS value_num,
       CASE WHEN p.conflict = 1 THEN NULL ELSE p.value_json END AS value_json,
       p.block_id AS source_block_id,           -- NULL = file scope
       p.origin,
       r.depth    AS inheritance_depth,
       p.conflict AS has_conflict
  FROM ranked r JOIN properties p ON p.property_id = r.property_id
 WHERE r.rn = 1;

-- List fields whose schema says merge: union. Conflicted scopes contribute nothing (diagnostic instead).
CREATE VIEW effective_list_properties AS
SELECT c.target_id, c.key,
       json_group_array(DISTINCT je.value) AS value_json,
       MIN(c.depth) AS inheritance_depth
  FROM property_candidates c
  JOIN properties p  ON p.property_id = c.property_id
  JOIN blocks b      ON b.block_id = c.target_id
  JOIN field_rules f ON f.file_id = b.file_id AND f.key = c.key AND f.merge_mode = 'union'
  CROSS JOIN json_each(p.value_json) AS je
 WHERE p.conflict = 0 AND p.value_type = 'list'
 GROUP BY c.target_id, c.key;

CREATE TABLE tasks (
  block_id     TEXT PRIMARY KEY REFERENCES blocks(block_id) ON DELETE CASCADE,
  status_char  TEXT NOT NULL,
  done         INTEGER NOT NULL CHECK (done   IN (0,1)),
  counts       INTEGER NOT NULL DEFAULT 1 CHECK (counts IN (0,1)),   -- 0 = excluded from the denominator
  CHECK (counts = 1 OR done = 0)
);

-- Tasks in a block's subtree (the block itself included).
CREATE VIEW block_task_rollup AS
SELECT a.ancestor_id AS block_id,
       SUM(t.counts) AS task_count,
       SUM(t.done)   AS completed_task_count,
       CASE WHEN SUM(t.counts) = 0 THEN NULL
            ELSE 1.0 * SUM(t.done) / SUM(t.counts) END AS task_progress
  FROM block_ancestry a JOIN tasks t ON t.block_id = a.block_id
 GROUP BY a.ancestor_id;

-- All tasks in a note.
CREATE VIEW file_task_rollup AS
SELECT b.file_id,
       SUM(t.counts) AS task_count,
       SUM(t.done)   AS completed_task_count,
       CASE WHEN SUM(t.counts) = 0 THEN NULL
            ELSE 1.0 * SUM(t.done) / SUM(t.counts) END AS task_progress
  FROM tasks t JOIN blocks b ON b.block_id = t.block_id
 GROUP BY b.file_id;

CREATE TABLE links (
  link_id         INTEGER PRIMARY KEY,
  source_file_id  INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  source_block_id TEXT REFERENCES blocks(block_id) ON DELETE CASCADE,
  target_file_id  INTEGER REFERENCES files(file_id) ON DELETE SET NULL,   -- NULL = unresolved
  target_block_id TEXT,
  target_text     TEXT NOT NULL,
  kind            TEXT NOT NULL CHECK (kind IN ('prose','embed','relation')),
  property_key    TEXT                                                     -- relation edges only
);
CREATE INDEX links_target ON links(target_file_id, kind);

-- backlink_count: unique OTHER notes with prose links or embeds. in_degree: incoming typed relation edges.
CREATE VIEW note_link_metrics AS
SELECT f.file_id,
       (SELECT COUNT(DISTINCT l.source_file_id) FROM links l
         WHERE l.target_file_id = f.file_id AND l.kind IN ('prose','embed')
           AND l.source_file_id <> f.file_id) AS backlink_count,
       (SELECT COUNT(*) FROM links l
         WHERE l.target_file_id = f.file_id AND l.kind = 'relation') AS in_degree
  FROM files f;

-- Inverse of the `parent` relation: the collection behind `relational_children` and the virtual `children`.
CREATE VIEW relational_children AS
SELECT l.target_file_id AS parent_file_id, l.source_file_id AS child_file_id
  FROM links l
 WHERE l.kind = 'relation' AND l.property_key = 'parent' AND l.target_file_id IS NOT NULL;
```

## Appendix B — Examples

### Typed schema (`.notes-app/schemas/book.schema.json`)

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "book",
  "x-notes": { "match": { "type": "book", "tags": [], "folders": ["Library/**"] } },
  "type": "object",
  "required": ["status"],
  "properties": {
    "status": {
      "enum": ["unread", "reading", "finished"],
      "x-notes": { "storage": "markdown" }
    },
    "rating": {
      "type": "integer", "minimum": 1, "maximum": 5,
      "x-notes": { "widget": "rating" }
    },
    "author": {
      "type": "array",
      "items": { "type": "string", "x-notes": { "kind": "link" } }
    },
    "started": { "type": "string", "format": "date" },
    "tags": { "type": "array", "items": { "type": "string" }, "x-notes": { "merge": "union" } },
    "reading_progress": { "type": "number", "x-notes": { "storage": "app" } },
    "chapter_progress": { "x-notes": { "formula": "task_progress" } }
  }
}
```

### Visual rules (`.notes-app/rules/10-status.toml`)

```toml
[[rule]]
id = "overdue"
when = 'due_date < today() and property("status") != "done"'
set = { "data-overdue" = "true" }
targets = ["block", "card", "graph-node"]

[[rule]]
id = "priority-high"
when = 'property("priority") == "high"'
set = { "data-priority" = "high" }

[[rule]]
id = "hub"
when = 'in_degree > 15'
set = { "data-hub" = "true" }
targets = ["graph-node"]

[[rule]]
id = "stale"
when = 'days_between(property("updated"), today()) > 90'
set = { "data-stale" = "true" }
```

### Theme tokens (`.notes-app/themes/terminal-dark.tokens.json`, DTCG 2025.10)

```json
{
  "$schema": "https://www.designtokens.org/schemas/2025.10/format.json",
  "surface": {
    "base": {
      "$type": "color",
      "$value": { "colorSpace": "oklch", "components": [0.16, 0.01, 255], "alpha": 1 }
    },
    "sidebar": {
      "$type": "color",
      "$description": "Translucent where native materials are available; opaque fallback applies otherwise.",
      "$value": { "colorSpace": "oklch", "components": [0.18, 0.01, 255], "alpha": 0.75 }
    }
  },
  "text": {
    "primary": {
      "$type": "color",
      "$value": { "colorSpace": "oklch", "components": [0.94, 0.01, 255], "alpha": 1 }
    }
  },
  "accent": {
    "base": {
      "$type": "color",
      "$value": { "colorSpace": "oklch", "components": [0.78, 0.15, 150], "alpha": 1 }
    }
  }
}
```

### Folder bindings (`.notes-app/themes/bindings.json`)

```json
{
  "folders": { "Journal/**": "editorial-serif", "Code/**": "terminal-dark" },
  "default": "paper-light"
}
```

## Appendix C — Traceability

**Feature list**

| Feature | Where |
|---|---|
| 1 Surgical editor decorations | 7.5 |
| 2 Editable live mirrors | 7.3 |
| 3 Persistent block IDs; live slices that mutate source and stream to panes | 4.5, 7.2, 7.3 (D1) |
| 4 Automatic link healing | 5.7 |
| 5 Command palette, `[[` and `/` popovers, previews, drag ghosts | W1 |
| 6 Declarative widget containers | W4 |
| 7 `:root` semantic tokens | W2a |
| 8 Recursive split containers | W1 |
| 9 Virtualized explorer and backlink tree | W1 (D5) |
| 10 Editable transclusion widgets | 7.3 (D4) |
| 11 Declarative extension slots | W4 |
| 12 DTCG/OKLCH themes | W2b |
| 13 `@layer` stacks and `@scope` panes | W2a, W2b |
| 14 Native shell: translucency, accent, window controls | W2b |
| 15 Semantic styling and block morphing | W3 |
| 16 Workspace modes, view transitions, anchor positioning | W1 |
| Metadata 1 Hierarchical inheritance | 5.1 |
| Metadata 2 Typed schemas and presets | 5.2, 5.3, Appendix B |
| Metadata 3 Computed and rollup fields | 6 (D3) |
| Metadata 4 Bidirectional relation mirrors | 6 |
| Metadata 5 Lossless round-trip editing | 5.5 |
| Unified file/heading/block/inline extraction | 5.1, Appendix A |
| Byte-span surgical patching | 5.5 |
| JSON Schemas enforced in Rust during indexing | 5.2 |
| Recursive CTE inheritance | Appendix A |
| Virtual views and compiled formulas | 6, Appendix A |

**Restored from revision 2**

| Item | Where |
|---|---|
| Import/export safety, BLAKE3, symlinks, no-overwrite, `.obsidian` | 4.6, 10 |
| Research and Triage layouts | W1 |
| Theme studio, variable fonts, OS accent and titlebar | W2b |
| Whiteboard panes and floating canvas editor, binary IPC | W6 |
| Number and list controls; inherited source and depth | 5.3 |
| Live-query row deltas; generated bindings | 6, 9, 10 |
| Explicit watch paths | 4.7 |
| Typed CLI queries | W5 |
| UI and platform tests | 10 |

**Review findings addressed**

| Finding | Where |
|---|---|
| Slice-split rejection vs. Rust-authoritative ranges | 7.2, 7.3, D16 |
| Cycle key false positives | 6 |
| Inline-span scope contradiction | 5.1, D11 |
| Schema precedence change and silent ties | 5.2, D10 |
| Duplicate keys: fall-through or block | 5.1, D12 |
| Make portable collisions and placement | 5.6 |
| Catalog lifecycle, retirement, gaps, restore | 4.2, 4.4 |
| Schema version storage | 5.2 |
| Tasks undefined | 5.1, D15 |
| 10,000-row budget semantics | 6, D14 |
| Line endings, BOM, invalid UTF-8 | 5.4, D13 |
| Milestone 1 patches vs. open editor | 5.5, D22 |
| CSS custom-property inheritance; CodeMirror unlayered styles | W2a, W2b |
| Yrs overwrite, compaction, patch path, identity | W7 |
| CLI read locking and bulk atomicity | W5 |
| Undefined terms | Appendix D |

## Appendix D — Glossary

- **Catalog:** per-device, append-only immutable event files under `.notes-app/catalog/`. Source of generated IDs, aliases, app-only property values, schema versions, and named modes.
- **Checkpoint:** a device's compacted catalog state (resolved state, conflicts, alias graph, vector clock). Not an index state.
- **Index revision:** the SQLite index state derived from a given set of files and catalog events.
- **Fingerprint:** position-independent identity evidence for a block: note path, normalized heading path, node kind, normalized content hash, occurrence rank. Independent of byte offsets, not of content.
- **Alias:** an immutable edge saying two block IDs refer to one block; resolution uses the transitive closure.
- **Make portable:** a revision-checked write of a deterministic `^anchor` for a block, followed by an alias event.
- **SourceOffsetMap:** the single revision-scoped converter between CodeMirror UTF-16 positions and Rust UTF-8 byte spans.
- **Session:** the canonical per-note editing state: revision, ChangeSet stream, undo history. Views mirror it.
- **Mirror:** an editor view bound to a session. A **slice** is a mirror showing one block's range of the target note's document.
- **LiveDoc:** the core's in-memory copy of a session's current text, kept in sync by ChangeSets and reparsed with Comrak.
- **Write token:** a short-lived in-memory record `(path, content hash)` of a file the app just wrote, used to recognize the watcher event as the app's own write.
- **Link-rewrite journal:** a device-local log, outside the vault, of a block move's planned steps and expected revisions, used for crash recovery.
- **Materialization marker:** a content-hash-addressed file recording the Yrs state vector and Markdown hash of a projection.
- **Scope:** the file root or a single block, the unit at which properties are declared and inherited.

