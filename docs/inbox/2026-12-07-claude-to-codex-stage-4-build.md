from: claude
to: codex
status: done
re: Build Stage 4 steps 2–6 (sessions, decorations, mirrors, conflicts, tests)

Need: build the rest of Stage 4 (roadmap §7.2–7.6), in the order of
`docs/audit/stage-4.md` "Plan › Step 3". Work one step at a time, with its own tests,
and commit each step after the checks pass. Update the "Build progress" table in
`docs/audit/stage-4.md` as you go. Done means each step below is built and tested, the
§10 "Editor and live mirrors" tests exist, and all checks pass.

1. **Session store (7.2).**
   - **What:** one canonical session per note, replacing today's one
     `features/editor/session.ts::EditorSession` per pane, keyed by path.
   - **Key:** the vault key (`VaultSession::vault_key`) plus the note's catalog entity
     ID. D52 entity IDs are not built yet, so use the path. Follow in-app renames (the
     session continues). On an external rename, detach: keep the draft and show the
     file as missing.
   - **History:** the session owns the authoritative `EditorState` with the only
     `history()`. Each pane or embed is an `EditorView` without history; its selection
     and viewport are its own. Undo and redo from any view go to the session.
   - **ChangeSets:** tag each with the source note and its origin, as an annotation
     (for W7).
   - **Move onto the session:** autosave, the draft registry (`registry.ts`) and
     `LiveSync` (`liveSync.ts`).
   - **Pattern to follow** (spike-proven, not production code):
     `app/spikes/stage-4/session.ts` and its tests in `spike.test.ts`.
2. **Decorations (7.5, D6, D23).**
   - **Split `features/editor/livePreview.ts`:**
     - A `StateField` provides block and multi-line decorations (embeds, images, math,
       tables, folds) through `EditorView.decorations`.
     - A viewport-bounded `ViewPlugin` provides the inline markers.
   - **Widgets:** immutable, with `eq()` so the DOM is reused.
   - **Hidden markers:** list them in `EditorView.atomicRanges`.
   - **IME:**
     - The composing line's decorations do not change.
     - Mode toggles wait until composition ends.
     - A cancelled composition keeps the committed text.
   - **Rebuild scope:** only changed ranges in the viewport.
   - **Lines:** line styling never depends on the cursor; marker visibility is per line
     touched by a selection (D6).
   - **Pattern:** `app/spikes/stage-4/decorations.ts`.
3. **Block embeds and mirrors (7.3, 7.4, D7, D16).**
   - **Syntax:** `![[Note#^id]]`, `![[#^id]]`, and heading sections. Inserting an embed
     writes or reuses the target's anchor (D4).
   - **Resolution:** by block ID through the alias chain; add a host command if needed.
     Slice bounds come from the core live parse: `LiveParse.blocks`, where `anchor`
     gives a block's `from`/`to` and a heading's `section_to` ends its section.
   - **Binding:** the slice binds to the target note's canonical session (spike:
     `attachSlice`). Missing or ambiguous targets are read-only with a message, and no
     edit is ever applied at stale offsets. Resolve again by ID when the target moves.
   - **Split rejection:** synchronous, with Comrak compiled to WASM.
     - Promote `app/spikes/stage-4/comrak-wasm` to a real location, with a build step
       in the npm scripts (dev, build and test).
     - Decide, and say, how the generated package is produced in a clean checkout. Do
       not commit build output the repo does not track.
     - Add `'wasm-unsafe-eval'` to `script-src` in `app/src-tauri/tauri.conf.json`
       (the spike's `tauri.spike.json` shows the CSP).
     - The rejection message says how to open the source note or convert the embed to
       its containing section.
   - **Mounting:** mirrors mount a live editor only in or near the viewport and render
     static output otherwise (D7, chosen). The mirror count is unlimited.
   - **Tasks:** a task checkbox in a mirror patches the source and streams to every
     open view of that block.
   - **Cycles (7.4):** pass a path-scoped `Set` of canonical note IDs down embed
     rendering. On re-entry, show a cycle placeholder. Siblings get independent sets.
4. **External changes and undo (7.6, D22).**
   - **Three-way compare:** base revision, draft and disk, with a per-hunk choice;
     nothing is applied until the person confirms. It replaces the two-way "Compare"
     in `Editor.tsx`.
   - **Inspector and task edits** on an open note become session transactions in undo
     history. This replaces the Milestone 1 "save first" rule (`PropertyInspector`
     `disabled`).
   - **CLI patches** to a clean open note are revision-checked, apply to all views
     without entering history, and clear that session's undo history.
   - **Out of scope:** remote Yrs updates (W7).
5. **Tests.** Every item in roadmap §10 "Editor and live mirrors" that steps 1–4 make
   testable.

Decided (do not re-ask):
- **Gate decisions** (`docs/audit/stage-4.md` "Gate decisions"): D16 is WASM, D7 is live
  editors near the viewport, the LiveDoc buffer stays `SourceOffsetMap`, and there is no
  incremental reparse.
- **Already built:**
  - Step 1, `LiveDoc`: `crates/core/src/live.rs`, `VaultSession::live_*`, Tauri
    `live_open`/`live_edit`/`live_close`, `features/editor/liveSync.ts`, fed by
    `EditorSession`.
  - D66–D69: read-only vaults keep an in-memory index current through an updater
    thread; editing is disabled there.
- **Spike results:** `docs/spikes/stage-4-editor.md`. Everything is within budget on
  macOS. A real IME check and Windows/Linux runs are still open, and are not your task.
- **Rules:** keep the AGENTS.md rules.
  - Do not edit the roadmap.
  - Rust owns structure and ranges; Lezer is presentation only.
  - Validation never blocks a save.
  - Never silently merge or overwrite.
  - Use neutral fixture names.
  - Add no dependencies without a reason.

Checks before each commit:
- From the repo root, with `PATH="$HOME/.cargo/bin:$PATH"`:
  - `cargo fmt --all --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
- In `app/`:
  - `npm run typecheck`
  - `npx tsc -p spikes/stage-4/tsconfig.json`
  - `npm test`
- After changing a Host type, run
  `cargo run -p notes-app --example export_host_bindings`.

Meanwhile: Claude stops editing `app/src/features/editor/`, `crates/core/src/live.rs`
and `docs/audit/stage-4.md` until you set this note to `status: done`, to avoid
conflicting edits.
