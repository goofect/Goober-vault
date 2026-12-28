# Notes app architecture

## Package boundary

- `crates/core/` owns vault scanning, Markdown parsing, the rebuildable index, search,
  note reads and revision-aware saves. It has no Tauri dependency.
- `crates/ext/` owns extension manifests and the Wasmtime runtime (W4). It depends on
  `notes-core` and has no Tauri dependency.
- `crates/library/` is the Encyclopedia Library (W8, D157): folder and EPUB readers,
  per-work SQLite + FTS5 indexes outside the vault, search, Reference suggestions,
  citations, and the sanitized reader HTML. It depends on `notes-core` for Markdown and
  has no Tauri dependency. It never writes into a vault.
- `crates/cli/` is the `notes` command line over `notes-core` and `notes-library`.
- `app/src-tauri/` is the Host API. Commands validate inputs and call `notes-core`; it
  owns the active `VaultSession` and sends typed events over Tauri channels.
- `app/src/` is the SolidJS renderer. Screens call the host client in `app/src/host/`;
  they do not invoke Tauri commands directly.
- `app/` is the only frontend package. Setup and commands are in `docs/development.md`.

## Code layout

Large modules are split by feature into child files, so one change touches one small
file and parallel work rarely meets in the same file.

- **Tests beside their module.** A core module's unit tests live in `<module>/tests.rs`,
  declared as `#[cfg(test)] mod tests;`, so they keep access to private items.
- **`VaultSession` by feature.** `session.rs` keeps opening, the index writer thread,
  the watcher and shared state. Its public methods live in `impl VaultSession` blocks in
  `session/`: `workspace`, `reading`, `live`, `lookup`, `views`, `schemas`, `properties`,
  `edits`, `catalog`, `files`, `definitions`, `migrations`, `canvas`, `collab`,
  `move_reports` and `query_subscriptions`. Methods stay on `VaultSession`, so callers do not
  change. A method that only sibling modules call is `pub(super)`.
- **Stores and features by topic.** `index.rs`, `catalog.rs` and `metadata.rs` keep their
  types and constants; their functions and impl blocks live in `index/`, `catalog/` and
  `metadata/`, one file per topic (for example `index/sync_pass.rs`, `index/read_*.rs`,
  `catalog/block_identities.rs`, `metadata/patching.rs`). Each parent re-exports the
  public items, so `crate::index::...` paths do not change.
- **Block moves by job.** `block_ops.rs` keeps the types and `create_note_if_absent`; the
  work is in `block_ops/`: `plan`, `extract`, `recovery`, `drive`, `journal`, `links`,
  `spans`, `structure` and `note_fs` (which holds the Windows folder handles). These
  import what they use by name instead of `use super::*`.
- **Layout files by concern.** `layouts.rs` keeps the types; the work is in `layouts/`:
  `ordered`, `registry`, `edit`, `tree_edits`, `arrange`, `directory`, `parse` and
  `parse_panel`. These import what they use by name instead of `use super::*`.
- **Host commands by feature.** Command bodies live in `app/src-tauri/src/commands/`, one
  file per feature (`vault`, `editor`, `properties`, `views`, `catalog`, `drafts`,
  `lookup`, `files`, `blocks`, `schemas`, `definitions`, `migrations`, `overlay`,
  `collab`, `library`, `shell`); `picked.rs` beside them opens the dialogs. The `generate_handler!` list stays in
  `lib.rs`, because the command registry tests read it from there.
- **Host client by feature.** `app/src/host/transport.ts` holds `invoke`, the vault
  generation and shared helpers; `app/src/host/api/<feature>.ts` holds the methods, one
  file per Rust command module, plus a few for single surfaces (`canvas`, `context`,
  `extensions`, `identityLinks`). `app/src/host/index.ts` spreads them into the single
  `host` object that screens use.
- **The property panel by part.** `features/editor/PropertyInspector.tsx` loads a note's
  properties and lays the panel out; `features/editor/inspector/` holds the value helpers,
  the note link picker, the writes, the field controls, the transitions, the rows and the
  lower sections.
- **The workspace shell by part.** `features/workspace/Workspace.tsx` owns the Dockview
  instance and wires its effects; `features/workspace/shell/` holds the panel contents, the
  dock areas, applying a declared layout, pruning, docks and spaces, moves, the commands,
  and saving and restoring the arrangement. State two parts write is in `shell/applied.ts`.
- **Layers in the core.** The top-level modules form a DAG with one enforced layer at each
  end:
  - *Domain*: pure logic with no files, SQLite or threads (`constructors`, `css`,
    `diagnostic`, `error`, `fingerprint`, `formula`, `graph`, `inference_rules`,
    `index_keys`, `keymap`, `markdown`, `platform`, `predicates`, `rules`,
    `source_offset`, `value_type`). They use only each other.
  - *Everything else*: stores (vault files, the SQLite index, the catalog, storage
    locations, locks, drafts) and features (`metadata`, `query`, `views`, `block_ops`,
    `ops`, `search`, `migrate`, `context`, ...). These are not strict layers: the index
    uses `metadata`, `query` and `views`, for example. What holds is that no two modules
    depend on each other in a circle.
  - *Session*: `VaultSession`, the one front door that owns the writer thread and the
    watcher. Only `lib.rs` names it.

  `crates/core/tests/architecture.rs` fails on a dependency cycle, on any module but
  `lib.rs` naming `session`, and on a domain module using anything outside the domain
  list it keeps. When a lower module needs something from a higher one, move the shared
  piece down (as `fingerprint`, `value_type` and `diagnostic` were) rather than import up.

## System design principles

How the general system design advice (for example the GeeksforGeeks system design
tutorial) applies to a single-user desktop app. Much of that advice is for networked
services and does not apply here: no load balancers, CDNs, sharding, replication, CAP
trade-offs or microservices. One process serves one person's vault.

| Principle | Where it lives in this app |
| --- | --- |
| Architectural style | A modular monolith: one Rust core, one host, one renderer, layered as above. Splitting into services would add IPC and failure modes with no scaling gain. |
| Modularity and interfaces (LLD) | Modules split by feature on each side of the Host API (`session/`, `commands/`, `host/api/`), mostly with matching names. The Host API is the only interface between renderer and core. |
| SOLID: dependency direction | No dependency cycles, and the domain modules depend only on each other; `tests/architecture.rs` enforces both. `VaultSession` is a facade: callers see one type, features live in their own files. |
| API gateway | The Tauri host: it validates inputs, checks the vault generation, and is the only path from the renderer to the core. The renderer never sends SQL or formulas. |
| Message queue | The bounded queue into the single index-writer thread. A full queue or missed watcher event schedules a full reconciliation instead of dropping work. |
| Event-driven architecture | Typed `VaultEvent`s over Tauri channels, tagged with a generation so stale events are dropped. Catalog state is an append-only event log per device. |
| Event error handling | A busy index write retries up to three times with a growing wait (100, 200, 300 ms); a pass that still fails is reported as `index_failed` and marks the next pass a full reconciliation. A block-move sweep retries with capped exponential backoff (250 ms doubling, at most 30 s). Each catalog event carries a random ID, so replaying one twice is harmless. Events from a retired or restored device go to `.notes-app/catalog/conflicts/` instead of being applied: the app's dead-letter folder. There is one writer, so these retries need no jitter. Collaboration sync is the exception: several devices retry against the same synced files, so its backoff has ±20% jitter (D118). |
| Event sourcing | App-only data is an append-only catalog of events per device; checkpoints are the snapshots, and pruning after every active device acknowledges a checkpoint is the compaction. Events and checkpoints carry `format_version`; one the app does not understand stops that device's replay and is reported, never skipped or rewritten. |
| Rate limiting and back-pressure | Watcher bursts are coalesced; extension calls run with fuel, memory and wall-clock limits; queries are paged and cancellable. |
| Caching | SQLite is a derived, rebuildable index. Typed `cache_<name>` tables are checked against their oracle in CI (D42, D126). |
| Consistency and reliability | Revision-checked atomic writes; stale revisions conflict instead of merging. Renames are journalled and finished or dropped on the next open. Evicted files are unavailable, never deleted. |
| Fault tolerance | Read-only mode when no local folder can hold the index (D66); invalid UTF-8 opens read-only; validation never blocks a save. |
| Backup and recovery | `vault_backup_workspace` copies `.notes-app/` (and, if chosen, a draft snapshot) with a BLAKE3 manifest and verifies the copy after writing. A restored device is detected and gets a new device ID, so sequence numbers are never reused. The index is never backed up: it is rebuilt. |
| Security | Extensions are WASM with no WASI and one host import; note HTML is sanitized; the index and drafts never live inside the vault; a command that reads or writes outside the vault takes only a path picked in a dialog the Host opened (`app/src-tauri/src/picked.rs`). |
| Testing and CI | Unit tests beside each module (`<module>/tests.rs`), integration tests in `crates/*/tests`, UI tests with Vitest, all run by `checks.yml`. `tools/check-size.mjs` fails a source file that grows past 1,200 lines (older large files have their own ceilings). `tools/check-case.mjs` fails two names that differ only in letter case, which macOS and Windows confuse. |
| Observability | `metrics` (startup time, memory), the diagnostics and Problems panels, and typed `index_failed` events. |
| Design patterns | Facade (`VaultSession`), Command (Host API commands and extension commands), Observer (`VaultEvent` subscriptions and live queries), Registry (predicates, derivations, rules, layouts, the command palette, all filled from declared files), Strategy (view kinds and value types chosen by declaration, D25). |
| DRY in the build | Shared dependency versions (`serde`, `rusqlite`, `tempfile`, `wat`, ...) are declared once in the root `[workspace.dependencies]`. |
| KISS and YAGNI | Features the roadmap marks proposed, deferred or spike-gated are not built. |

## Object-oriented design in Rust

Rust has structs, traits and modules instead of classes and inheritance, so the four
OOP pillars (as in the GeeksforGeeks OOP concepts page) map like this. UML views of the
same structure are in `docs/uml.md`.

| Concept | How the code does it |
| --- | --- |
| Class and object | A struct with an `impl` block. `VaultSession` is the object a vault is opened as; its methods are grouped by feature in `session/*.rs`. |
| Encapsulation | Fields are private; state that several features share sits behind a small type that owns its lock and its rules. `MoveReports` keeps its bound on finished reports and its "did anything visible change" check; `QuerySubscriptions` owns the diff between a subscription's last rows and a new result. Callers ask questions and hand over values; none reach into the map. Module privacy (`pub(super)`, `pub(crate)`) hides helpers from the rest of the crate. |
| Abstraction | The session depends on `EventSink` (a trait with one method, `publish`), not on any receiver: the host's channel forwarder, the CLI and tests are implementations, and any `Fn(Vec<VaultEvent>)` closure is one already. The renderer depends on the `host` object, not on Tauri. |
| Inheritance | Not used. Rust shares behaviour through traits and composition instead, which avoids deep hierarchies. |
| Polymorphism | Open sets use traits (`EventSink`, blanket-implemented for closures). Closed sets the roadmap fixes use enums matched exhaustively, so the compiler finds every place a new case must be handled: writer `Job`s, `VaultEvent`s, view kinds, value types. |
| Composition | `VaultSession` owns `Shared`, which owns its components (`MoveReports`, `QuerySubscriptions`, the read-only `IndexReader`): they are created with the session and dropped with it. |
| Aggregation | The catalog and the current vault snapshot are held by `Arc` and can be shared or replaced (a new snapshot after each pass) without the session ending. |
| Association | Commands in the host use a `VaultSession` without owning it; it belongs to `AppState` and is replaced when another folder opens. |

When adding shared state to the session, prefer a new component with private fields and
named methods over another `Mutex` field on `Shared`.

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
  save files). It explicitly watches app-owned `.notes-app` folders and ignores other
  hidden paths. Short-lived write tokens compare current bytes before an app write echo is
  ignored. External edits are discovered by re-walking and comparing hashes; they are
  never written back automatically. A pass after events hashes only notes that are new,
  whose size or modification time changed, or whose path the watcher or the app
  reported; opening, missed events and requested reconciliations hash everything.
- A pass writes the index in an open transaction (a rebuild included) and commits it
  together with the new vault snapshot, under a lock that queries combining the two
  (search, backlinks, link resolution) also take. Readers never see a half-built index or
  an index that does not match the file list.
- The core emits typed events such as `file_changed`, `file_renamed`, `index_updated`,
  `diagnostics_changed`, and `index_failed`. The host forwards them through Tauri channels.
  The renderer sends no SQL. A live view subscribes to a saved or declared query
  (`query_subscribe`), and the session sends it only the rows that changed.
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
durable block identity. Source ranges are stored with the file hash and are checked
against the current revision before a source edit. Front matter is stored as its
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

## Catalog and transfer

Generated block IDs live in `.notes-app/catalog`, not in Markdown or SQLite. They are random
UUIDs (older `device:counter` IDs are still read). The per-user device ID and last event
sequence live beside the index. Fingerprints use the
vault-relative note path, normalized heading path, Comrak node kind, NFC/LF content hash,
and occurrence rank; authored anchors are not part of that fingerprint. A vault read uses
provisional IDs and does not mint catalog identities. Explicit edits mint an ID, and app
edits or moves append identity transitions.

External edits can leave a durable block ID without a current block. The index reports that
orphan and lists exact candidates matching its authored anchor or normalized content hash.
One unique candidate elsewhere is marked as a probable move, but the catalog changes only
after `block_identity_relink` confirms the chosen candidate. Competing fingerprint IDs and
catalog sequence gaps are reported through `CatalogSyncUpdated`; gaps are retried after a
short delay. Checkpoints carry a vector clock and compacted identity, alias, schema, device,
and property state. Each registered active device acknowledges a checkpoint before its
covered event files can be pruned. Device retirement requires explicit confirmation. A
retirement records the last sequence the retiring device had seen from the retired one;
anything the retired device wrote after that is never applied. If it returns, it starts a
new device ID and writes those events to `.notes-app/catalog/conflicts/` instead of
publishing them. Restoring a device's local counters from a backup is detected the same
way (events in the vault above the local sequence): it also starts a new device ID, and the
old one is retired with every event already in the vault kept.

A fingerprint's heading path is the chain of headings a block sits under (a heading
includes itself), kept as separate texts, so identical blocks in different sections have
different fingerprints and deleting one section never hands its identity to the other.

A save, property edit or task toggle is committed by the file write. If recording the
identities afterwards fails (for example a local catalog gap pauses new events), the
save still reports `saved`; the failure arrives as an `index_failed` event and the block
is reviewed by the next reconciliation. `block_identity_dismiss` drops a review the person
does not want to act on.

The Host API exposes `vault_import` (read-only source, collision-safe copy and per-file
BLAKE3 checks), `vault_export_obsidian` (visible Markdown only), and
`vault_backup_workspace` (selected `.notes-app` data with a verified manifest). `.obsidian`
and other hidden files are preserved by import, while hidden paths are never indexed.
A copy that does not match its source is removed and listed under `mismatched`; symlinks,
special files and unreadable entries are listed under `skipped` with the reason.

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
  - `crates/core/tests/baseline.rs`: parallel indexing matches sequential parsing for
    blocks, links, and tag membership across 200 notes. Eight simultaneous save callers
    run while four threads search; saves do not conflict with themselves, each final save
    reaches both the file and the index, and every observed runtime `IndexUpdated` event
    comes from the same thread named `index-writer`.
  - `index.rs` `reader_connection_cannot_write`: query connections are opened read-only
    and SQLite refuses their writes.
  - `app/src/features/file-tree/FileTree.test.tsx`: with 10,000 notes, the tree puts only
    the rows in view plus overscan in the page (more than 15, fewer than 100), while its
    spacer still has the full height.

## Extensions, caches and context slices

These are specified in `docs/implementation-roadmap.md`, and are built.

- **Extensions (W4, D123, D128).** Built in `crates/ext` (see the package boundary
  above); the host forwards `extension.invoke` and the enable list. An extension is a
  core WASM module with no WASI whose only import is `notes_host.request`. Each
  invocation gets a fresh `Store` with fuel, memory and wall-clock limits. Extensions
  never write to disk or SQLite: patches they propose go through the revision-checked
  save path after the person confirms them. The enabled list is device-local, beside the
  index, never inside the vault.
- **Caches (D42, D126).** Materialized caches that come with typed queries are named
  `cache_<name>`. Each is checked in CI against a reference view or a named code oracle
  (D104). The derived tables above (`tags`, `aliases`, `blocks`) are not caches.
- **Context slices (W5, D127).** `notes context <context-id> <note-path>` prints a bounded,
  read-only text packet about a note and its neighbors, built by the core. The Host API
  request is `context.compile`. It does not write anything, and the same input gives the
  same bytes.

## Real-time collaboration (W7)

Off unless `.notes-app/collab.json` shares the note's folder or the whole vault
(`{ "vault": true }` or `{ "folders": ["Shared"] }`). Code: `crates/core/src/collab*`,
`session/collab.rs`, `commands/collab.rs`, and in the renderer `features/editor/collab.ts`.

- **Shared document.** A shared note's open live session gets a Yrs text holding the
  editor's LF text (UTF-16 offsets, as CodeMirror). Every device renders it to the same
  bytes with the note's BOM and its one line terminator; a note that mixes terminators is
  not shared, because rendering it would normalize them (D41). The first device writes a
  *seed* from the saved text. Seeds are deterministic (the Yrs client ID comes from the
  text), so two devices that start at once from the same text do not duplicate it; a
  second seed with different text is refused, never merged.
- **Logs (transport).** Each device appends one immutable file per update to
  `.notes-app/yrs/<note-entity-id>/<device-id>/<sequence>.json`, with a BLAKE3 of the
  update. The sync provider moves the files. Readers apply each device's contiguous
  prefix and stop at a gap, a bad hash or an unknown format ("sync incomplete").
- **One writer.** `.notes-app/materializations/<note-entity-id>.json` holds a 30 s lease,
  the hash of the last materialized bytes, and the hash of an external edit that paused
  writing. Only the holder writes the `.md`, through the ordinary revision-checked save
  (so with a write token). Others only check the file. Nothing reads the `.md` back into
  Yrs, so a write cannot start a loop, and two holders at once write identical bytes.
- **External edits.** Bytes no materialization wrote pause writing for every
  device; the editor shows its conflict banner and three-way compare, and the confirmed
  text becomes one shared edit that is written over the version compared.
- **Sync loop (D118).** A watcher event on `yrs/`, `materializations/` or `collab.json`
  makes open shared editors pull. A pass that cannot finish returns a delay (250 ms,
  doubling, 30 s cap, ±20% jitter, reset on progress); the editor waits it, and "Retry
  sync" in the status bar goes at once.
- **Editor.** Every request that changes the core's shared document runs with nothing
  else in flight (`LiveSync.exclusive`). Typing during it is rebased with CodeMirror
  change mapping. Remote edits apply with `addToHistory: false` and a remote origin and
  are never fed back. Cmd+Z on a shared note is Yrs's `UndoManager`, scoped to this
  device's own text edits (D108).

## Current limits

- The host keeps one active vault session per app process.
- A watcher notification still walks the whole folder again, although only new, changed or
  reported notes are hashed. This favors correctness and simple recovery.
- The revision check narrows stale-save risk but cannot provide a portable filesystem
  compare-and-swap against an unrelated process that writes at exactly the same time.
- Renames do not re-point links whose resolution changes because a new name now collides
  with theirs.