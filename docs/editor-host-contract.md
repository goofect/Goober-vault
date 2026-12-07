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
  parks its text in memory; the status bar lists it under *Not saved*, and reopening the
  note restores it as a conflict (never saved without a choice).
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

## Integration (done)

- The note pane is live preview only: `NoteView` mounts `<Editor>`; there is no source mode and no rendered
  reading view in the UI. `note_render` is no longer called by the UI.
- `index.tsx` sends every `VaultEvent` to `dispatchToEditors` before `handleVaultEvent`;
  the editor follows renames of the open note and reports the new path back.
- Opening another folder closes the note and awaits `flushEditors()` first.
- Links: a click on a formatted `[[wikilink]]` or `[text](path)` follows it; on the line
  being edited (syntax visible) Mod-click or Mod-Enter does.
- Live preview is decorations only (`livePreview.ts`); the text saved is exactly the
  text typed. A task checkbox click is an ordinary edit (`[ ]` ↔ `[x]`). Not drawn yet:
  tables, images and embeds, math, footnotes; they show as Markdown. Front matter shows
  as raw YAML until there is a properties view.

## Open requests for the host (proposed)

1. **Flush before the window closes or the app quits.** The UI cannot delay closing, so
   the last up-to-1.5 s of typing can be lost on quit, and parked conflict text is lost
   on any quit. Proposed: `host.onCloseRequested(handler: () => Promise<void>)`, where
   the host waits for the handler (the UI calls `flushEditors()`) before closing, with a
   time limit, plus the window permission it needs. Same for app quit (Cmd-Q).
2. **Keep parked conflict text across restarts** (not in the vault). Proposed: a
   draft store in the app data folder, e.g. `draft_put(path, text)`,
   `draft_take(path) -> string | null`, `draft_list() -> string[]`, keyed per vault.
