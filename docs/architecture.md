# Notes app architecture

## Package boundary

- `crates/core/` owns vault scanning, Markdown parsing, the rebuildable index, search,
  note reads and revision-aware saves. It has no Tauri dependency.
- `app/src-tauri/` is the Host API. Commands validate inputs and call `notes-core`; it
  owns the active `VaultSession` and sends typed events over Tauri channels.
- `app/src/` is the SolidJS renderer. Screens call the host client in `app/src/host/`;
  they do not invoke Tauri commands directly.
- `app/` is the only frontend package. Setup and commands are in `docs/development.md`.

## Vault open and index

1. The host opens a `VaultSession` on a blocking thread and places the index under the
   app's local data directory, outside the chosen vault. A BLAKE3 hash of the canonical
   vault path gives each vault its own SQLite file.
2. `Vault::open` walks the folder and records paths and metadata only. It skips hidden
   files by policy, does not follow symlinks, and records unreadable entries, special
   files, and names the Host API cannot address as diagnostics.
3. `Index::sync` compares current file bytes to stored BLAKE3 hashes using bounded
   buffers. It loads and parses a note body only when the hash differs. Changed notes are
   parsed in bounded batches, and one SQLite transaction replaces their derived rows.
   The index stores FTS terms and parsed metadata, not note bodies.
4. Search reads paths from FTS and reads matching notes from disk only to build snippets.
   Rendering and `note_read` also load one requested note on demand. The editor receives
   the source revision with that body; it does not preload all note bodies. Invalid UTF-8
   is displayed with replacement characters and reported; saving such a note is not
   supported.

## Changes after opening

- Startup initializes and syncs the one SQLite writer connection before transferring it
  to a single named worker thread. A bounded queue accepts watcher notifications and
  post-save indexing notifications. App-originated writes are serialized by the save
  service before their indexing notification is queued. Bursts are coalesced; a full queue
  or watcher rescan request schedules a full reconciliation so dropped notifications are
  recoverable.
- The watcher ignores access-only events and hidden paths (including this app's temporary
  save files). External edits are discovered by re-walking and comparing hashes; they are
  never written back automatically. A pass after events hashes only notes that are new,
  whose size or modification time changed, or whose path the watcher or the app
  reported; opening, missed events and requested reconciliations hash everything.
- A pass writes the index in an open transaction (a rebuild included) and commits it
  together with the new vault snapshot, under a lock that queries combining the two
  (search, backlinks, link resolution) also take. Readers never see a half-built index or
  an index that does not match the file list.
- The core emits typed events such as `file_changed`, `file_renamed`, `index_updated`,
  `diagnostics_changed`, and `index_failed`. The host forwards them through Tauri channels.
  There are no frontend SQL strings or live-query subscriptions.
- Every `vault_open` gets a higher generation. Events travel as `{ generation, event }`,
  and the host client drops those from older generations; reads whose answer arrives after
  another folder opened are refused with `vault_changed`. Steps that must see one vault
  are single commands (`vault_snapshot`, `embed_load`). Writes are not refused: they go
  to the vault they were sent to. The UI flushes editors before switching folders, through
  the lifecycle the app coordinator registers (`state/lifecycle.ts`).
- SQLite WAL lets ordinary reads and writes overlap, but lock timeouts remain possible;
  busy errors are retryable and are returned as `index_busy` to callers.

## Block and property data

Authored block anchors are identities only while their source text preserves them. A
heading path, ordinal, line, or byte range is a location in one indexed revision, not a
durable block identity. Source ranges are stored with the file hash and must be checked
against the current revision before any future source edit. Front matter is stored as its
raw YAML text plus a JSON tree when parsing succeeds, preserving nested values and lists.

Lookups read derived tables, never note bodies:

- `tags`: body `#tags` (with their line) and front matter `tags`/`tag`, with a lower-case
  key, since tags compare case-insensitively. A tag query includes nested tags.
- `aliases`: front matter `aliases`/`alias`, used with `files.title_key` for link
  suggestions.
- Headings and primary block IDs come from `blocks`; front matter queries use SQLite's
  JSON functions on `frontmatter_json`.

What counts as a link, tag, block ID or heading is fixed by `spec/obsidian-syntax.json`,
which the core and the editor are both tested against (`docs/obsidian-syntax.md`).

## File operations

`ops.rs` creates notes and folders (never replacing a file), moves things to the vault's
`.trash` folder, and renames or moves notes, attachments and folders. A rename rewrites
every link that resolved to what moved: wikilinks, embeds and Markdown links, keeping
fragments, aliases and labels. The new link uses the bare name when it is unique after the
move and the old link did not spell out a folder; otherwise the path.

A rename is planned in full (each linking note's text before and after, with its
revision) and journalled beside the index, outside the vault, before anything moves. Notes
are rewritten through the revision-checked atomic write. A note edited after planning is
skipped, never overwritten. Opening a vault finishes an interrupted journal, or drops it if
the move never happened. The last finished journal is kept for `undo_rename`. The session
reports the moves as `FileRenamed`, even when rewriting a moved note's own links changed
its hash.

## Stage 0 baseline (2026-12-07)

The starting point for `docs/implementation-roadmap.md`, recorded so later stages change
it knowingly:

- **Editor that ships:** CodeMirror 6 with `@lezer/markdown`, live preview only (no source
  or reading mode). Milestone 1 stays on it (roadmap D22).
- **Characterization tests:**
  - `crates/core/tests/baseline.rs`: parallel indexing stores exactly the links and tags
    that parsing one note at a time finds (it fails if results are paired with the wrong
    notes); eight threads save at once while four threads search, no save conflicts with
    itself, no search fails, and each note's last save reaches the index (a word only that
    save contains is found) and the file. It does not assert that exactly one thread
    writes the index; saves are serialized by the session's save lock and indexed by its
    `index-writer` thread.
  - `index.rs` `reader_connection_cannot_write`: query connections are opened read-only
    and SQLite refuses their writes.
  - `app/src/features/file-tree/FileTree.test.tsx`: with 10,000 notes, the tree puts only
    the rows in view plus overscan in the page (more than 15, fewer than 100), while its
    spacer still has the full height.

## Current limits

- The host keeps one active vault session per app process.
- Watcher notifications currently trigger a vault reconciliation rather than a path-only
  incremental update. This favors correctness and simple recovery; large-vault scan cost
  still needs measurement.
- The revision check narrows stale-save risk but cannot provide a portable filesystem
  compare-and-swap against an unrelated process that writes at exactly the same time.
- Block-property writes, plugins, and live queries are not implemented. Renames do not
  re-point links whose resolution changes because a new name now collides with theirs.
