# Editor ↔ host contract (live preview)

Code: `app/src/features/editor/`. The editor calls the host only through `EditorBackend`
(`contract.ts`), which `hostBackend` maps onto the existing Host API:

| Editor needs | Host API (as implemented) |
| --- | --- |
| `read(path)` | `host.noteRead` → `NoteSource { path, text, revision, lossy }` |
| `save(path, text, base)` | `host.noteSave` → `SaveOutcome` (`saved { revision }` \| `conflict { disk }`) |
| `check(path, base)` | `host.noteCheck` → `NoteState` (`unchanged` \| `changed { disk }` \| `missing`) |
| image attachment URL | `host.linkResolve` → vault-relative `LinkTarget.path`; `host.assetUrl(path)` → current-vault image URL |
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
2. **`note_create(path, text) -> String`. Implemented (2026-12-06).** It accepts only a
   safe vault-relative Markdown path, requires the parent folder to exist, and never
   overwrites (`already_exists`). By the person's decision there is no save-as and no
   naming prompt: *New note* creates `Untitled.md` (or `Untitled 2.md`…) in the selected
   folder at once and puts the cursor in its title; editing the title renames the file.
   A removed note still keeps the *Copy my text* recovery action.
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
  Images (vault and web) are drawn; note HTML goes through the Rust sanitiser.
- Files: the tree, context menu, commands and keys create notes and folders, rename
  (F2, in place, or by editing the note's title), move (drag and drop), trash and undo
  the last rename. Link, heading and block suggestions come from `linkSuggest` and
  `noteAnchors`; tag suggestions and the Tags view from `tagList`; search understands
  `#tag`, `tag:x`, `[key]` and `[key:value]`. Backlinks show under the note.

## Open request for editor integration

1. ~~**Render vault images.**~~ **Done (2026-12-06).** The editor shows images with
   `linkResolve` + `assetUrl`, with a message when one is missing or not an image. Web
   images load directly: the window's CSP allows `http:`/`https:` images (the person's
   decision); `script-src` is unchanged. Show images in `![[image.png]]` embeds and Markdown
   `![](image.png)` nodes. Image widgets should call `linkResolve` then `assetUrl` and
   handle missing or unsupported attachments. The Host serves URLs only for the active
   vault, and switching folders invalidates prior image URLs.
2. ~~Sanitise HTML fragments for live preview.~~ **Implemented (2026-12-06).** At the
   person's request the sanitiser is in Rust: `notes_core::sanitize_html` (ammonia),
   exposed as `html_sanitize(fragments) -> Vec<String>` / `host.htmlSanitize`, and used by
   `render_markdown` for embeds as well. It keeps formatting tags (`details`, `kbd`,
   `mark`, `font`, tables, media…), `class`, `id`, `data-*`, `aria-*` and inline `style`
   filtered to visual CSS properties (colour, type, spacing, borders, size, flex/grid).
   It removes scripts, `on*` handlers, `javascript:` URLs, frames, objects, forms,
   `<style>` elements and layout-escaping properties (`position`, `inset`, `z-index`).
   The editor draws HTML blocks only from the sanitised answer (the source as text if
   the host fails) and inline tag attributes only once cleaned, caching by source. The
   CSP still keeps `script-src` without `'unsafe-inline'` as a second line.

## Catalog and transfer Host API (roadmap Stage 1) — implemented

Commands (`host.*`) and events are in the generated bindings. Status: **implemented**
(Rust, host client and bindings); the renderer side is `app/src/features/catalog/`.

| Need | Host API |
| --- | --- |
| Blocks whose identity an outside edit lost, with exact candidates | `blockIdentityReviews()`; events `identity_review_updated` |
| Person says it is the same block | `blockIdentityRelink(blockId, candidateId)`; the core re-checks the candidate against the published index and refuses a stale choice |
| Person says it is not | `blockIdentityDismiss(blockId)` |
| "Sync incomplete" and competing identities | `catalogSyncStatus()`; event `catalog_sync_updated` (also sent right after `opened`) |
| Devices that share the vault | `catalogDevices()` (`is_local` marks this one); `catalogDeviceRetire(deviceId, confirmed)` refuses `confirmed = false` and the local device |
| Import another vault (source only read) | `vaultImport(source, destination)` → `ImportReport` |
| Obsidian export (Markdown only) | `vaultExportObsidian(destination)` → `ImportReport` |
| Backup of `.notes-app` with a checked manifest | `vaultBackupWorkspace(destination, options)` → `BackupReport`; destination must not exist |

UI behaviour this relies on:

- Reviews are never applied without a click on a listed candidate. A refusal (the target
  changed) is shown as an error and the list is read again.
- A save that succeeded is never turned into an error by catalog trouble; the trouble is an
  `index_failed` event.
- `pickFolder(title)` takes a title so the import, export and backup dialogs say what the
  folder is for.
- After a clean import the imported folder is opened; any `mismatched` file stops that and
  is shown as an error. Reports stay in the status bar until closed.
- Not built yet (later stages): block-ID lookups for the property inspector, schema
  resolution (`schema.resolve`), named modes (`mode.save`/`mode.delete`).

## Host implementation status

Close flushing and persistent conflict drafts are implemented and integrated in the Host
and UI. Image resolution and the Host URL endpoint are implemented: `link_resolve` can
return attachment paths, and `host.assetUrl(path)` serves supported images only from the
active vault. Switching vaults invalidates URLs from the previous vault.

Index lookups are implemented (Claude, at the person's request, 2026-12-06):
`linkSuggest(query)`, `noteAnchors(path)`, `tagList()`, `tagNotes(tag)`,
`propertyNotes(key, value?)`, `propertyKeys()` and `propertyValues(key)`. The editor uses
all but `propertyKeys`/`propertyValues` (property autocompletion in the properties panel
is still to do).

File operations are implemented (same request): `noteCreate`, `folderCreate`,
`pathRename` (with link rewriting, a recovery journal and `renameUndo`) and `pathTrash`,
all used by the file tree, commands and the editable title.
