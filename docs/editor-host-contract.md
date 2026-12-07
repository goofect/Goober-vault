# Editor ↔ host contract (source mode)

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
- **Autosave** 1.5 s after the last edit, on blur, on Mod-S, and when leaving the note.
  No autosave while in conflict, read-only, or loading.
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

## Open requests for the host (Codex)

1. **Missing file on save/read.** A note deleted after the last scan comes back as a
   generic `io` error. The editor works around it by calling `check` after a failed save.
   Proposed: error code `not_found` for `ErrorKind::NotFound`.
2. **Recreate a deleted note.** No command creates a file, so "removed" offers only
   *Copy my text*. Proposed: `note_create(path, text) -> SaveOutcome`, refusing if the path
   exists (conflict), for a *Save again* action.
3. **Confirm `note_saved` is emitted for every successful `note_save`**, with the saved
   revision. The editor does not depend on it (the save result is authoritative) but
   uses it to ignore the echo.

## Integration (not done; outside `features/editor`)

- Mount `<Editor path={…} backend={hostBackend} />` where the note view is, behind a
  read/source switch (`app/src/features/note-view`, `app/src/state/vault.ts`).
- Forward every `VaultEvent` to `dispatchToEditors(e)` from `handleVaultEvent`.
- Before switching notes or closing the window, check `hasUnsavedEditors()`. Leaving a
  note flushes its save, but a save that ends in conflict after the editor is gone has no
  UI; switching away from a note in conflict should ask first.
