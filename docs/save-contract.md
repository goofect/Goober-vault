# Note save and external-change contract

This contract is implemented in `crates/core/src/note.rs`, coordinated by
`VaultSession` in `crates/core/src/session.rs`, and exposed through the
renderer-independent Host API as `note_read`, `note_check`, `note_save`, and
`note_save_edits`.

## Revisions

Every source read returns a revision containing the exact byte length, modification time,
and BLAKE3 hash of the bytes. The hash is the content comparison; modification time is
informational. `note_read` loads only the requested note body. Invalid UTF-8 is returned
with replacement characters and `lossy: true`, so the editor must keep it read-only.

`note_check(path, base)` hashes the current disk file and returns `unchanged`, `changed`
with its current revision, or `missing`. The editor can use this when an open tab becomes
active again or when it needs to recover from a missed watcher notification.

## Save behavior

`note_save(path, text, base)`:

1. Resolves `path` through the current vault snapshot and confirms it is a Markdown note.
2. Reads the current bytes and compares their hash with `base.hash`. If they
   differ, returns `{ outcome: "conflict", disk }` without writing. A save is asked for,
   so a note evicted to the cloud is downloaded, both to compare it and to carry its block
   identities over to the new text.
3. Writes new UTF-8 text to a hidden temporary file in the same directory, copies the
   existing permissions, flushes it, and checks the on-disk revision again immediately
   before replacing the note by rename. If that check finds a different revision, it
   returns a conflict and removes the temporary file.
4. On success, returns the new revision and queues indexing directly. The watcher is not
   relied on to notice app-originated writes.

App-originated saves are serialized in the session. A save based on a stale revision is
never knowingly allowed to overwrite an external edit. Portable filesystems do not offer
a cross-platform compare-and-swap rename, so a non-cooperating external writer could still
change the file in the very small interval between the final revision check and rename.

`note_save_edits(path, batches, base)` takes the editor's edit batches against `base`
instead of the whole text, and ends in the same `saved` or `conflict` outcome. A save is
committed by the file write: if recording block identities afterwards fails, the save
still reports `saved` and the failure arrives as an `index_failed` event.

## External edits

The watcher treats external changes as input. It coalesces notifications, then the worker
re-walks and reconciles the vault against its hashes. When a note changes, the new disk
revision is indexed and emitted as `file_changed`; the app does not rewrite the file.
An editor should compare its base revision and show a conflict or reload choice when that
event concerns an open dirty note. `note_check` provides a direct disk check when watcher
events may have been missed. `note_save` returns a conflict with the current disk revision
if the note changed between read and save; the editor should preserve the local draft and
offer reload or a deliberate copy/recovery flow rather than retrying with the new revision.

## Multi-file operations

`path_rename` moves a note or folder and rewrites links to it in other notes
(`crates/core/src/ops.rs`). A SQLite transaction cannot make filesystem renames atomic, so
the plan is journaled first in `journal/rename.json` in the vault's per-user data folder,
outside the vault:

- every rewrite is a revision-checked atomic save; a note that changed since planning is
  skipped and reported in `RenameReport.skipped`, never overwritten;
- an interrupted rename is rolled forward when the vault next opens, before the walk;
- the last finished rename is kept as `last-rename.json`, and `rename_undo` reverses it
  (the move and the rewritten links, again revision-checked).

Block moves use the link index to find `[[Source#^id]]` referrers. Before planning or
committing, the session queues an index barrier after app writes already in progress and
watcher changes already reported. It releases the coordination locks before waiting for
the index to publish those changes and looking up referrers. The commit rechecks the
indexed referrer set, then holds the app's save lock only while revision-checking and
writing the source, destination, and planned referrers. A background sweep checks the index
again after those writes and rewrites or reports any remaining indexed links. The sweep
does its index lookup and walk without the save lock, taking it only for each note's
revision check and atomic rewrite. As with `note_save`,
another process can write a referrer at the same moment and the index may not see it before
the sweep finishes; that link can remain pointed at the old note. The block itself has
already moved, and the normal watcher/reconciliation path can reveal the leftover later.

`note_create` and `folder_create` never overwrite an existing path (`AlreadyExists`).
`path_trash` moves to the vault's `.trash/` folder, as Obsidian does.
