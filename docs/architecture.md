# Architecture

How the code is put together today, and where a new feature goes. Read this with
[AGENTS.md](../AGENTS.md) (how to work) and use its topic table to find the rules
of one topic. [The rulebook](implementation-roadmap.md) says what the app must do; if this
page disagrees with the code, the code is right and this page is the bug.

## What the app is

A desktop notes app for Obsidian-compatible Markdown vaults: a Rust core, a Tauri 2 host and
a SolidJS + CodeMirror 6 renderer. The app ships no note types, property names, relations,
views, layouts or key bindings: people declare them in files under `.notes-app/`.

Five rules explain most decisions:

1. **Markdown is the truth.** Never put anything in a note that another editor would show as
   garbage, and never rewrite text nobody asked to change.
2. **Rust decides, the UI asks.** Parsing, validation, formulas, byte positions and writes
   happen in the core. The UI never sends SQL or a formula and never computes a byte offset.
3. **Declare, do not hardcode.** The only names code may know are the interop keys `tags` and
   `aliases` and the file fields `name`, `path`, `modified`.
4. **Never silently overwrite.** Every edit names the revision it was based on; a stale one is
   a conflict.
5. **The index is disposable.** Rebuilding it must give the same answers. The draft store and
   the rename and move journals are not rebuildable: never delete them.

## The layers

```text
 app/src        SolidJS renderer: screens, editor, commands
     |          typed calls and events only, through app/src/host/
 app/src-tauri  Host: validates, calls the core, forwards events
     |          Rust calls
 crates/core    notes-core: parsing, index, validation, formulas, patching, catalog, writes
     |
 vault files (*.md)  .notes-app/  per-user app data (SQLite index, drafts, journals)
```

| Path | What it is | May depend on |
| --- | --- | --- |
| `crates/core/` (`notes-core`) | Everything about vaults. No Tauri. | - |
| `crates/ext/` | Extension manifests and the Wasmtime runtime. No Tauri. | core |
| `crates/library/` | Encyclopedia Library: readers, per-work indexes, search, PDF to ZIM. Never writes into a vault. | core |
| `crates/cli/` | The `notes` command line. | core, library |
| `app/src-tauri/` | The Host API (Tauri commands and events). | core, ext, library |
| `app/src/` | The renderer. The only frontend package is `app/`. | the Host API |
| `app/wasm/comrak/` | Comrak compiled to WASM, to check block slices in the editor. | - |
| `spec/` | `obsidian-syntax.json` (what counts as a link, tag, block ID), `table-cells.json` (how a table row splits into cells), JSON Schemas of every declared file, their fixtures. | - |
| `fixtures/` | Test data, including `fixtures/extensions/`. | - |
| `tools/` | Checks and build scripts (Node). | - |
| `app/spikes/` | Throwaway experiments. Not part of the app. | - |

## Where data lives

| Place | Holds | Synced | Rebuildable |
| --- | --- | --- | --- |
| The vault: `*.md` and attachments | Note text, Markdown properties, authored `^block-id` anchors | by the person's own tool | no |
| `.notes-app/` in the vault | Schemas, predicates, views, layouts, keymap, themes, rules, the catalog, `vault.json` | with the vault | no |
| Per-user app data | SQLite index, drafts, device ID and counters, rename and move journals, workspace state, extension enable list, the library | never | index and library indexes only |

The index never goes inside the vault or a synced folder.

## Words used in the code

- **Scope**: where a property belongs, the file root or one block. **Effective value**: the
  nearest scope's value, so blocks inherit from parents; `!unset` cancels one.
- **Placement**: whether a value is written in Markdown or only in the catalog (`app`).
- **Catalog**: append-only event log in `.notes-app/catalog/`, one folder per device.
- **Block identity**: an authored `^id` in Markdown, or a generated UUID that lives only in
  the catalog and is re-found by a content **fingerprint**.
- **Revision**: the exact bytes of a file (Markdown), or the current events of one
  `(entity, key)` (app values). Two different types.
- **Predicate**: a declared kind of link. **View**: a saved table, list, board, tree or graph.
  **Layout**: the declared split tree of **panels** in the window.
- **Diagnostic**: a reported problem. It never blocks a save.

The [rulebook glossary](implementation-roadmap.md#glossary) has the rest.

## How a note is read and written

Reading: a scan or the watcher sees a file, Comrak parses it, the single writer thread puts
blocks, links, tags and properties (with byte spans) into SQLite, and the UI asks the core,
which answers from the index with value, type, source and diagnostics.

Writing, for example setting a property in the inspector:

1. The UI sends "set `status` on note N, based on revision R".
2. The core finds the value's byte span and checks the file is still at R. If not, it
   returns a conflict and writes nothing.
3. It replaces only those bytes, writes a temporary file, renames it over the note and
   records a write token so the watcher knows the change is its own.
4. The index updates and a typed `VaultEvent` updates the UI.

Positions: the core counts UTF-8 bytes, CodeMirror counts UTF-16 units over LF text. All
conversion goes through `SourceOffsetMap` (`crates/core/src/source_offset.rs`). Line endings
and a BOM are preserved; invalid UTF-8 opens read-only.

## Core modules (`crates/core/src/`)

A module `x.rs` keeps the types; larger ones keep their code in `x/`, one file per topic,
with unit tests in `x/tests.rs`. Modules form a dependency DAG that
`crates/core/tests/architecture.rs` enforces: **domain** modules (pure: no files, SQLite or
threads) use only each other, no cycles, and only `lib.rs` names `session`. To share
something with a lower module, move it down rather than import up.

| Job | Modules |
| --- | --- |
| Front door | `session` (`VaultSession`: writer thread, watcher, events; public methods by feature in `session/`) |
| Files and saving | `vault`, `note`, `ops` (create, rename, move, trash, restore), `block_ops` (journalled block moves), `write_token`, `link_source`, `lock`, `storage`, `platform`, `identity`, `drafts`, `transfer` |
| Markdown | `markdown` (the only parser), `yaml`, `live` (parse for open editors), `source_offset`, `view_block` |
| Index and search | `index` (SQLite, derived), `index_keys`, `search`, `query` |
| Properties and schemas | `metadata` (extract, match, patch), `value_type`, `constructors`, `formula`, `derivations`, `rules`, `migrate` |
| Ontology | `predicates`, `inference_rules`, `concepts`, `mapping`, `correspondences`, `semantic_export` |
| Identity and sync | `catalog`, `fingerprint`, `matching`, `collab` |
| Declared UI | `views`, `graph`, `layouts`, `keymap`, `theme`, `looks`, `css`, `free_form`, `style_maker`, `context` |
| Contracts and helpers | `defaults_contract`, `spec_schemas`, `ordered_json`, `diagnostic`, `error` |

## Host (`app/src-tauri/src/`)

- Commands are in `commands/<feature>.rs`; `lib.rs` registers them in one
  `generate_handler!` list, which tests read.
- `bindings.rs` lists every type that crosses to the renderer. TypeScript in
  `app/src/host/bindings/` is generated from it; never edit it by hand.
- `picked.rs` opens native dialogs. A command may touch a path outside the vault only if the
  person picked it in such a dialog.

## Renderer (`app/src/`)

| Path | What |
| --- | --- |
| `App.tsx`, `index.tsx` | Start-up |
| `commands.ts` | Every action as a named command; the palette and key bindings read this registry |
| `host/` | `transport.ts` (invoke, vault generation), `api/<feature>.ts` (one per Rust command module), `index.ts` joins them into `host`. Screens never call `invoke` themselves |
| `state/` | App-wide stores: the open vault, lifecycle, appearance, guards |
| `styles/` | Semantic tokens and component CSS. Use a token, never a literal colour |
| `features/editor/` | CodeMirror editor, live preview, property inspector (`inspector/`), collab |
| `features/workspace/` | Dockview workbench; `shell/` holds panels, docks, moves, saved arrangement |
| `features/arrange`, `looks`, `theme` | Rearranging the layout, per-note looks, themes |
| `features/file-tree`, `trash`, `sidebar`, `tabs`, `history`, `folders`, `search`, `commands` | Finding and opening notes |
| `features/views`, `canvas`, `pages`, `record`, `backlinks`, `note-view` | Ways of showing notes |
| `features/definitions`, `relations`, `constructors`, `migrations`, `extract` | Dialogs that declare or change types, relations and notes |
| `features/catalog`, `conflicts`, `problems`, `rules`, `metrics` | Identity reviews, conflicts, diagnostics, rule styles, status bar |
| `features/library` | Library manager, Reference panel, reader |
| `features/settings` | The Settings window |
| `features/extensions`, `icons`, `states`, `start` | Extension commands, icons, empty states, first screen |

Tests sit beside their file (`*.test.ts(x)`, Vitest).

## Adding a feature

First find the rule (`REQ-*`) that covers it; if none does, the rulebook needs one before the
code (see [AGENTS.md](../AGENTS.md)). Then, only as far as the feature needs:

1. **Core logic** in the module that owns the job above, with tests. Rust owns anything about
   notes, properties, links or files.
2. **Session method** in `session/<feature>.rs` if it needs the open vault.
3. **Host command** in `app/src-tauri/src/commands/<feature>.rs`, registered in `lib.rs`.
4. **Types**: derive `TS`, add them to `bindings.rs`, then
   `cargo run -p notes-app --example export_host_bindings`.
5. **Client method** in `app/src/host/api/<feature>.ts`.
6. **Screen** in `app/src/features/<feature>/`, plus a command in `app/src/commands.ts` if it
   is an action.
7. **Docs**: the requirement, its topic spec and its row in [status.md](status.md), then
   `node tools/check-spec.mjs`.

Special cases:

| Adding | Also touch |
| --- | --- |
| A panel kind | `core/src/layouts/`, `spec/schemas/layouts.schema.json`, `core/src/style_maker.rs`, `features/workspace/layoutProjection.ts`, `LayoutEditor.tsx`, `shell/panelContent.tsx`, `features/arrange/contents.ts`, the `data-panel-kind` row of [free-form-css.md](free-form-css.md#18-hooks-contract) |
| A command | A place in `features/workspace/defaultLayout.json`, or an entry in `places.test.ts` that says where else it shows (`REQ-WRK-68`) |
| A declared file format | A schema in `spec/schemas/`, fixtures in `spec/fixtures/` |
| Markdown syntax | `spec/obsidian-syntax.json` (`spec/table-cells.json` for table rows): core and editor are both tested against it |
| An index column or table | `docs/contracts/schema.sql`; `cache_*` tables need an oracle |
| A setting with a shipped default | `docs/contracts/defaults.toml` |
| A library source format | A reader in `crates/library/src/source/`; see [the library spec](encyclopedia-library.md) |
| A CLI command | `crates/cli/src/main.rs` |

Common mistakes: hardcoding a property or type name; offset arithmetic outside
`SourceOffsetMap`; writing a note from anywhere but the revision-checked save; rewriting all
front matter to change one value; treating an evicted file as deleted; blocking a save on a
diagnostic; building a `deferred` or `gated` rule; adding compatibility code for old data (the
app has never shipped).

## Library and PDF conversion (`crates/library/`)

`registry` lists works, `indexer` builds one SQLite + FTS5 index per work on one background
thread, `search`, `suggest` and `rank` query them, `source/` reads folders, EPUB and ZIM in
place, `sanitize` and `html` make article HTML safe, `citation` writes `ref:` links.

PDF conversion is separate: `pdf.rs` loads the file (untrusted, with size limits) and writes
a ZIM; `pdf_text.rs` lays glyphs out as lines, raised and lowered runs and fractions;
`pdf_brackets.rs` rebuilds matrices from bracket pieces; `pdf_table.rs` finds tables between
ruled lines; `pdf_figures.rs` finds drawings and photographs with a renderer (hayro) and draws each as a PNG, and `pdf_text.rs` puts a mark for it in the reading order and keeps the text drawn inside it as the picture's alternative text; `pdf_paths.rs` rewrites drawing operators the parser ignores; `pdf_fonts.rs` corrects fonts that
label their glyphs wrongly, with the per-font tables in `pdf_glyphs.rs`. To add a font, draw
its glyphs, compare them with what the converter writes, and add a table row with a test.
Behaviour and limits: [the library spec](encyclopedia-library.md).

## Vault open and index

1. The host opens a `VaultSession` on a blocking thread and places the index under the
   app's local data directory, outside the chosen vault. The ID in `.notes-app/vault.json`
   gives each vault its own folder there, `vaults/<vault_id>/`.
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

- `tags`: body `#tags` (with their line) and front matter `tags`, with a lower-case
  key, since tags compare case-insensitively. A tag query includes nested tags.
- `aliases`: front matter `aliases`, used with `files.title_key` for link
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
is reviewed by the next reconciliation. `block_identity_dismiss_review` drops a review the person
does not want to act on.

The Host API exposes `vault_import` (read-only source, collision-safe copy and per-file
BLAKE3 checks), `vault_export_obsidian` (visible Markdown only), and
`vault_backup_workspace` (selected `.notes-app` data with a verified manifest). `.obsidian`
and other hidden files are preserved by import, while hidden paths are never indexed.
A copy that does not match its source is removed and listed under `mismatched`; symlinks,
special files and unreadable entries are listed under `skipped` with the reason.

## File operations

`ops.rs` creates notes and folders (never replacing a file), moves things to the vault's
`.trash` folder and back, and renames or moves notes, attachments and folders. A rename rewrites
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

## Extensions, caches and context slices

Specified in [the rulebook](implementation-roadmap.md), and built.

- **Extensions (W4, D123, D128).** Built in `crates/ext` (see the package boundary
  above); the host runs it (`extensions.rs`) and keeps the enable list. An extension is a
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
  request is `context_compile`. It does not write anything, and the same input gives the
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