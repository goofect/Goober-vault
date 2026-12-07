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
  never written back automatically.
- The core emits typed events such as `file_changed`, `file_renamed`, `index_updated`,
  `diagnostics_changed`, and `index_failed`. The host forwards them through Tauri channels.
  There are no frontend SQL strings or live-query subscriptions.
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

## Current limits

- The host keeps one active vault session per app process.
- Watcher notifications currently trigger a vault reconciliation rather than a path-only
  incremental update. This favors correctness and simple recovery; large-vault scan cost
  still needs measurement.
- The revision check narrows stale-save risk but cannot provide a portable filesystem
  compare-and-swap against an unrelated process that writes at exactly the same time.
- Multi-file rename journals, editor UI, block-property writes, plugins, and live queries
  are not implemented.
