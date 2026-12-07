# Editor ↔ host contract (live preview)

Code: `app/src/features/editor/`. The editor calls the host only through `EditorBackend`
(`contract.ts`), which `hostBackend` maps onto the existing Host API:

| Editor needs | Host API (as implemented) |
| --- | --- |
| `read(path)` | `host.noteRead` → `NoteSource { path, text, revision, lossy }` |
| `save(path, text, base)` | `host.noteSave` → `SaveOutcome` (`saved { revision }` \| `conflict { disk }`) |
| `check(path, base)` | `host.noteCheck` → `NoteState` (`unchanged` \| `changed { disk }` \| `missing`) |
| vault events | `file_changed`, `note_saved`, `file_removed`, `file_renamed`, `file_created` |

## Editor behaviour this relies on

- **Base revision.** Every save sends the revision the buffer was last loaded or saved as.
  The host refuses it when the disk differs; the editor never retries by itself.
- **One save at a time.** Requests during a save coalesce into one follow-up. Edits made
  during a save keep the buffer dirty.
- **Autosave, never a prompt.** Saves 1.5 s after the last edit, when the editor or the
  window loses focus, on Mod-S, and when leaving the note. No autosave while in
  conflict, read-only, or loading. Nothing ever asks "save changes?".
- **Text that cannot be saved is kept, not asked about.** Leaving a note in conflict
  parks its text through `draftPut`; the status bar lists it under *Not saved*, and
  reopening the note restores it as a conflict (never saved without a choice). The UI
  deletes the stored copy only after the text is restored, discarded, or saved.
- **External change, clean buffer:** reloaded silently (cursor kept, not added to undo).
- **External change, dirty buffer:** conflict. Nothing is overwritten. The person chooses:
  *Use the disk version* (discard theirs), *Keep mine and overwrite* (save with the
  current disk revision as base), or *Compare* (disk text shown beside theirs).
- **Own-save echo:** events for the note that arrive during a save are held until it
  settles; an event whose hash equals the new base is ignored.
- **Missed events:** the editor calls `check` when the window regains focus.
- **Deleted or moved on disk:** conflict "removed"; text is kept, *Copy my text* offered.
- **Byte-exact round trip:** the editor uses the file's own line separator (`\r\n`, `\r`
  or `\n`). Notes with mixed line endings, and `lossy` notes, open read-only.

## Resolved Host decisions

1. **Missing files use `not_found`. Implemented.** An underlying I/O
   `NotFound` maps to HostError code `not_found`; a path absent from the current vault
   snapshot remains `not_in_vault`. `check` continues to return its `missing` state.
   The editor should treat both HostError codes as a removed note; its current
   `NOT_FOUND_CODES` set needs to add `not_found`.
2. **`note_create(path, text) -> SaveOutcome`. Deferred.** For now, a removed note keeps
   the *Copy my text* recovery action. When a create flow is added, it must accept only a
   safe vault-relative Markdown path, require its parent folder to exist, and never
   overwrite an existing path. An existing note should return a conflict with its current
   revision. This needs a deliberate editor recovery flow as well as the Host command.
3. **`note_saved` is not emitted for every successful `note_save`.** The save result is
   authoritative. A changed save emits `note_saved` after the index observes the exact
   saved revision. A successful no-op emits no event; if another writer replaces the file
   before reconciliation, the event reports that disk change as `file_changed` instead.
   The editor can ignore a same-hash echo and must handle `file_changed` as usual.
4. **Close and quit wait for the UI's save flush. Host API implemented.** The UI registers
   `host.onCloseRequested(() => flushEditors())`. Rust intercepts native window-close and
   app-quit requests, then sends a typed close request to that handler. The host waits up
   to 15 seconds; a rejection or timeout cancels closing, leaving the app open. The guard
   is enabled only while a handler is registered. Rust owns the native close operation,
   so the UI does not need a window-close permission.
5. **Parked conflict text survives restart outside the vault. Host API implemented.** The
   per-vault app-data store exposes `draftPut(path, text)`, `draftList()`,
   `draftRead(path)`, and `draftDelete(path)`. `draftRead` does not remove the copy; the
   UI deletes it only after restoration or resolution, so a restart during restore cannot
   lose it. The store accepts safe vault-relative paths, including paths to notes that
   have since been removed.

## Integration (done)

- The note pane is live preview only: `NoteView` mounts `<Editor>`; there is no source mode and no rendered
  reading view in the UI. `note_render` is used only for `![[note]]` embeds.
- `index.tsx` sends every `VaultEvent` to `dispatchToEditors` before `handleVaultEvent`;
  the editor follows renames of the open note and reports the new path back.
- Opening another folder closes the note and awaits `flushEditors()` first.
- `index.tsx` registers `flushEditors` with `host.onCloseRequested`. A flush saves every
  open note, waits for notes just closed, and writes the text of any note still in
  conflict with `draft_put`; if a draft cannot be written it rejects, which cancels the
  close (text is never dropped).
- Drafts: leaving a note in conflict writes `draft_put`; opening a folder lists
  `draft_list` under *Not saved*; reopening the note reads `draft_read` and restores it as
  a conflict; `draft_delete` runs only when that note is later closed with nothing unsaved.
- Links: a click on a formatted `[[wikilink]]` or `[text](path)` follows it; on the line
  being edited (syntax visible) Mod-click or Mod-Enter does.
- Live preview is decorations only (`livePreview.ts`, `blocks.ts`); the text saved is
  exactly the text typed. Edits come only from deliberate clicks: a task checkbox
  (`[ ]` ↔ `[x]`) and the properties panel, which rewrites only that property's lines.
- Drawn: headings, emphasis, highlight, code, links, wikilinks, tags (click: search),
  comments, footnotes, quotes, callouts, bullet/numbered/task lists (hanging indent),
  rules, tables, inline and block math (KaTeX, loaded on first use), front matter as
  properties, and `![[note]]` embeds (`link_resolve` + `note_render`, sanitised HTML).
  Images show a placeholder (open request 1).

## Open requests for the host (proposed)

1. **Show vault images in the web view.** `![[diagram.png]]` and `![](diagram.png)` show a
   placeholder. Proposed: enable Tauri's asset protocol scoped to the open vault (the CSP
   already allows `asset:` images) and add `host.assetUrl(path) -> string` (via
   `convertFileSrc`) for a vault-relative path from `link_resolve`.
2. **Sanitise HTML fragments for live preview.** HTML blocks in a note (`<div>…</div>`,
   `<details>`, tables written in HTML) stay as source until the host can clean them.
   Proposed:
   - Rust: `html_sanitize(fragments: Vec<String>) -> Vec<String>`, output in input order.
     The same ammonia policy as `render_markdown` (share `sanitize()` in
     `crates/core/src/markdown.rs`, made `pub`), applied to the fragment as HTML with no
     Markdown processing. Pure: no vault access, no index, works with no vault open.
   - Bound fragment count and total size (e.g. 64 fragments, 1 MiB) and return an
     error code for over-limit input rather than truncating.
   - Host client: `htmlSanitize(fragments: string[]): Promise<string[]>`.
   - Tests: `<script>`, `on*=` handlers, `javascript:` URLs, `<iframe>`, `<form>` and
     `style` attributes are removed; `<kbd>`, `<details>`/`<summary>`, `<table>` survive.
   - Editor side is built: `previewHooks.sanitizeHtml` (`livePreview.ts`); HTML blocks
     are drawn only when it is set, so nothing changes until `NoteView` wires it to
     `host.htmlSanitize`. Inline formatting tags (`<kbd>`, `<sup>`, `<u>`…) do not need
     the host: the editor styles the text between them and never inserts HTML.

## Host implementation status

Both requested Host APIs are implemented. The editor still needs to register the close
handler and connect its parked-text lifecycle to the draft commands.
