# Notes App Implementation Roadmap

This document is self-contained: it holds the staged plan, the decision log, and the full feature list (Live Preview decorations, live mirrors, link healing, themes and native shell, semantic styling, metadata inheritance, typed schemas, declared predicates, views, layouts, shapes, transitions, migrations, and context slices). Terms are defined in Appendix D. Choices made while merging are tagged **(D#)** and collected in section 11 for confirmation.

## 0. How to use this document

This roadmap is a specification. It is complete, and it is dense. Two companion documents turn it into working instructions (D101):

- `docs/how-the-app-works.md` explains the design in plain words, with worked examples. Read it first, once, all the way through.
- `docs/build-playbook.md` gives the order of slices, recipes for common jobs, and what "done" means for each slice.

**Reading order for an agent that starts work.**
1. `AGENTS.md` (rules, ownership, commands).
2. `docs/how-the-app-works.md`.
3. The next slice in `docs/build-playbook.md`.
4. Only the roadmap sections that slice names, and the decisions they cite.

**Rules for reading this file.**
- Do not read it whole; it is about 250 KB. Find a section with `grep -n "^#"` and read a line range. Find a decision with `grep "D<number>"` and read its entry in section 11.
- A **(D#)** tag marks a decision. Section 11 holds its text. Numbers are never reassigned.
- Status words decide what you may build. Text that is *decided* (no qualifier) is built. Text marked *proposed*, *spike-gated*, *deferred*, or *optional*, or that says a spike decides, is **not** built until a decision confirms it. A feature this file does not mention is not built either; ask.
- A result, a pass, or a "done" claim applies to the platform it was measured on (D107). "Done on macOS" is not "done". Where a table has a cell per platform, a cell that was not run is not claimed.
- "Must", "never", and "only" state rules. "Proposal" and "proposed" do not.
- Each stage opens with **In plain words**, **Build order**, and **Done when** lines. They summarize and point. They decide nothing, and if one disagrees with the detailed text below it, the detailed text wins and the summary is the thing to report as wrong.
- This file is read-only for agents. Put questions in the report or an inbox message.

**Where things are.**

| Section | What it holds | Read it when |
|---|---|---|
| 1, 2 | Summary and the ten architecture invariants | Always, before the first slice |
| 3 | Stage 0 baseline | Starting the project or auditing what exists |
| 4 | Stage 1: app data, identity, transfer | Working on the catalog, IDs, import, export, backup |
| 5 | Stage 2: metadata and revision-checked editing | Working on properties, schemas, offsets, patching, the inspector, block moves |
| 6 | Stage 3: queries, formulas, relations | Working on expressions, predicates, views, caches |
| 7 | Stage 4: sessions, mirrors, Live Preview, undo | Working on the editor |
| 8 | Workstreams W1 to W7 | Working on layouts, themes, styling, extensions, the CLI, canvas, collaboration |
| 9 | Interfaces and data flow | Adding or changing a Host API request |
| 10 | Test plan | Deciding what to test for a slice |
| 11 | Defaults, decision log, open questions | Looking up a `D#` |
| Appendix A | Reference `schema.sql` | Working on the index tables and views |
| Appendix B | Example files | Writing a schema, layout, keymap, theme, or view |
| Appendix C | Traceability | Finding where a decision is used |
| Appendix D | Glossary | A word you do not know |

## 1. Summary

Markdown is the portable source of note content. App-owned durable state lives in `.notes-app/`. SQLite is a rebuildable index kept outside the vault.

The product keeps the full vision but is built in stages. Milestone 1 (Stages 1–2) makes transfer, identity, metadata, and revision-checked editing dependable. Stage 3 adds typed queries and formulas. Stage 4 adds CodeMirror sessions and live mirrors, gated by a synchronization spike. Everything else is an independent workstream (W1–W7) with its own exit criteria.

Start from the existing uncommitted work and preserve it: a single SQLite writer thread, parallel note parsing, a separate read-only index connection, and a virtualized file tree. Do not rebuild the stale single-mutex/Electron architecture described in earlier notes. The 100k-note, 10k-node, and 120 fps figures are profiling ideas, not release requirements.

Recommended order (adjustable): Stage 0 → Milestone 1 (Stages 1–2) → Stage 3 in parallel with W2a (tokens and layers) → Stage 4 (spike gate) → W1 → W5 → W2b → W4 → W3 → W6 → W7 (D116). W1's layout reader, fallback layout, pane host, docks, command registry, and palette need only W2a and Stage 2, so they may start before Stage 4. Only panels that need an editor session wait for it.

## 2. Architecture invariants

1. **Markdown** holds portable content, authored `^block-id` anchors, and portable properties (YAML frontmatter and `key:: value`).
2. **`.notes-app/`** holds schemas, predicates, the catalog (immutable events), materialization markers, rules, views, layouts, the keymap, migrations, contexts, themes, and Yrs logs. There is no `.vault/` directory (D2).
3. **SQLite** is derived, per user, outside the vault, and deletable. Block IDs are minted in the catalog and projected into the `blocks` table, so deleting or rebuilding the index never changes an ID (D1).
4. **Parser roles.** Comrak is the only Markdown parser for core and indexing. The same Comrak version and options may also be compiled to WASM for synchronous edit validation in the editor (Stage 4). `@lezer/markdown` is for editor presentation and decorations only; its tree never supplies indexed ranges.
5. **Rust owns** block IDs, structure, byte ranges, schema validation, formulas, and patching. The renderer never sends SQL or formula text for execution.
6. **One offset helper.** All UTF-16 ↔ UTF-8 conversion goes through `SourceOffsetMap` at the session/core boundary. No UI or feature module does its own byte or code-unit arithmetic.
7. **Never silently merge or overwrite.** Stale revisions conflict. A limit breach yields a diagnostic, never a partial result.
8. **Progressive enhancement.** Native materials, CSS `@scope`, anchor positioning, scoped view transitions, and WebGPU are enhancements. Correctness and readability never depend on them.
9. **Synced vs device-local.** Synced: vault files, `.notes-app/`. Device-local (per-user app data, never in the vault): device ID and counters, the link-rewrite journal, the SQLite index, the unsaved-draft store, `sync.json` (declared sync roots and conflict-copy patterns, D61), which layout is active, and current window geometry, zoom, and open tabs.
10. **Declare, don't hardcode (D25).** No core code refers to a note type, property name, predicate, view, or panel by name. Those come from files in `.notes-app/`. The one exception is a short closed list of Markdown and Obsidian interop keys that those tools define and users do not choose: `tags` and `aliases`. The list grows only by a recorded decision. A second closed list, the intrinsic file fields `name`, `path`, and `modified` (D96, D97), is not a property list at all: those values come from the file itself and are written nowhere. Code supplies only primitives: the value types, the expression grammar, the view kinds, the patch path, and a minimal fallback layout and keymap. Deleting every declared file leaves a working app.

## 3. Stage 0 — Baseline

- **In plain words.** Before adding anything new, prove that the pieces already in the code work, lock that in with tests, and make the SQLite and file-location rules safe. Users see no new feature.
- **Build order.** `docs/build-playbook.md`, slices 0.1 to 0.8: audit, writer thread tests, parallel parsing test, virtualized tree test, SQLite floor and settings, index and draft location rules, read-only vault, commit the baseline.
- **Done when.** Each existing piece has a characterization test; startup refuses SQLite below the floor; the index and drafts refuse a path inside the vault; a vault with no usable local folder opens read-only and stays current; the baseline is committed.

- Audit the uncommitted work and commit a baseline with characterization tests for the writer thread, parallel parsing, the read-only index connection, and the virtualized file tree.
- Record which editor the app ships today. Milestone 1 stays on it (D22).
- **SQLite version and settings (D45).** Bundle a SQLite that contains the WAL-reset corruption fix: 3.51.3, or 3.53.0 and later (3.52.0 was withdrawn). This is a rule on version numbers (D45), not a pin and not one threshold: the startup check accepts 3.51.3 and later 3.51 patch releases and every release from 3.53.0 on, and refuses everything else, which includes every 3.52 release (3.52.0 is the only one, and it was withdrawn) and anything below 3.51.3. Builds take the newest patch of a supported line at build time. The core asserts the linked version at startup and in CI. Connections use WAL, `synchronous = NORMAL`, `foreign_keys = ON`, a `busy_timeout`, and a `journal_size_limit`, and an idle-time `wal_checkpoint(TRUNCATE)` keeps the WAL file from growing under sustained writes. `mmap_size`, `temp_store`, `cache_size`, and `page_size` are set only from Stage 2 benchmark results, not copied from general tuning guides. The index file, its WAL, and scratch caches never sit inside a vault or any folder a sync client manages; the startup check warns when the resolved index directory is under a known sync root.
- **Every app-owned SQLite file (D50).** The version floor and the location rule apply to every SQLite file the app creates, not only the index. A store that cannot be rebuilt from vault files (for example durable unsaved-draft storage) differs in three ways: `synchronous = FULL`, it is never removed by "rebuild index", and it has its own backup option. It follows the same rule of staying outside any vault and any sync-managed folder.
- **Finding sync roots is best-effort (D50).** No API lists every sync folder, so the check never claims completeness. It combines: known default locations per OS and the provider config files where they are documented; provider marker files inside a tree (for example `.stfolder`, `.dropbox`); platform placeholder and reparse attributes on the path's ancestors; the filesystem type (network, FUSE); and the sync roots the user declares in the device-local `sync.json` (D61). A hit produces a warning. The actual guarantee is that the index defaults to the OS per-user app-data directory, and the app refuses an index or draft path inside the vault. **Fallbacks (D66).** The default is the OS's local, non-roaming data directory (for example `LocalAppData` on Windows), which network home folders do not redirect. If that location is remote or unwritable, the app offers a folder picker, and a chosen folder is remembered in the device-local `sync.json`. The picker is offered once per session, not on every action. A decline is not stored, because the place that would store it is the one that failed, so the next open offers it again. If no usable folder exists, the vault opens **read-only**: the index is built in memory, the writer thread, the draft store, and every catalog write are off, no device ID is minted, and nothing is written into the vault. A banner explains why and offers the picker. **Read-only vaults stay current (D69).** "No writes" means no durable writes: nothing goes to disk and nothing goes into the vault. The in-memory index is still maintained by the same file watcher and incremental parse pipeline as a normal vault, applied to the in-memory database by a single in-process updater (not the persistent writer thread). On watcher overflow or a dropped event the updater does a full in-memory rescan. The status bar shows "read-only" with the reason, and a manual Refresh action forces a rescan. Editing is disabled in this mode, so there are no app-originated changes to reconcile.

## 4. Milestone 1, Stage 1 — App data, identity, and transfer

- **In plain words.** Give every note and block an identity that survives edits, moves, and syncing between computers. Keep app-only data as an append-only event log that devices write separately and never edit. Make import, export, and backup safe: nothing in the source is changed, and nothing is overwritten.
- **Build order.** `docs/build-playbook.md`, slices 1.1 to 1.11: vault identity, device state, catalog write and read, device lifecycle, fingerprints and IDs, aliases and reconciliation, app-only values, watching and write tokens, checkpoints, transfer, spike ledger.
- **Done when.** The test groups "Transfer and safety" and "Identity and catalog" pass. The source vault is unchanged after an import. Restoring a backup never reuses a device ID or a sequence number. The spike ledger exists with every cell `not run`, and D40 stays proposed until it is full.

### 4.1 Layout

```text
<vault>/
  *.md                              portable content
  .obsidian/                        preserved byte-for-byte, never indexed or modified
  .notes-app/
    schemas/<schema-id>.schema.json     hand-editable working copies
    schemas/.versions/<hash>.json       immutable version blobs
    predicates.json                     declared relation predicates (6.1)
    tasks.json                          declared task statuses (5.1)
    vault.json                          vault identity (D67)
    catalog/<device-id>/<first-seq>.ndjson append-only event segments (4.2)
    catalog/<device-id>/checkpoint-<clock-hash>.json
    materializations/                   collaboration markers (W7)
    yrs/                                append-only update logs (W7)
    rules/*.toml                        visual and derivation rules (W3, 6.2)
    views/*.json                        saved views (6.3)
    layouts/*.json                      panel trees (W1)
    keymap.json                         key bindings (W1)
    migrations/*.json                   declared bulk refactors (5.8)
    contexts/*.json                     context slice specs (W5)
    themes/*.tokens.json, bindings.json theme tokens and theme bindings (W2, D113)

per-user app data (not synced):
  sync.json              device-wide: sync roots, conflict patterns, chosen local folder (D61, D68)
  vaults.json            vault_id to last known paths (hints only)
  vaults/<vault_id>/
    index.sqlite         derived index
    drafts.sqlite        durable unsaved drafts (not rebuildable)
    device.json          device ID, last_sequence, local_counter
    journal/             link-rewrite journal
    workspace-state.json active layout, open tabs, window geometry, zoom, per-panel column and sort overrides
```

- **Vault identity (D67).** `.notes-app/vault.json` holds `{ "vault_id": "<random id>" }`, minted on first open and synced with the vault. Per-vault device-local stores live under `<app-data>/vaults/<vault_id>/`: the index, the draft store, the device ID and its counters, and the link-rewrite journal. The path is kept only as a hint, so a moved vault reuses all of them. `sync.json` is device-wide and not keyed by vault. A new vault ID means a new device ID, so restore detection (4.2) works per vault. If one device registers two vault paths with the same ID, the app asks whether the second is a copy; a copy gets a new ID. The ID is not a secret and grants nothing. **Invalid or unwritable file (D77).** `vault.json` is the only source of the ID. A missing file in a writable vault is created. A file that is present but invalid, or that cannot be written, refuses a writable open: the vault opens read-only (D66, D69) under an in-memory ID that is never stored, with a banner naming the cause. There is no path-keyed store and no ID derived from the path. The invalid file is never overwritten silently. The banner offers "Back up and recreate", which copies the bad file aside and writes a new `vault.json` with a new ID. Drafts and per-vault state stored under the old ID do not reattach, and the dialog says so. That action is the one explicit, user-requested write a read-only session may make, and the vault can be reopened writable after it.

### 4.2 Catalog events

- The target layout appends events as one JSON line each to **per-device NDJSON segment files** (D40, proposed). Until the spike ledger below is complete, writers produce one immutable file per event, and readers accept both layouts. A line is `{format_version, device_id, sequence, lamport, kind, entity, payload, line_hash}`, where `line_hash` is the BLAKE3 of the other fields. Kinds: `device.register`, `device.retire`, `device.ack`, `identity.mint`, `identity.transition`, `alias.add`, `property.set`, `property.resolve`, `schema.version`, `schema.resolve`, `migration.apply`.
- **Segments.** Only the owning device writes its segments. A segment is named `<first-seq>.ndjson` and rolls over at 500 events or 1 MiB. A segment is closed once the same device has a later segment or a checkpoint covers it, and closed segments are never modified. A reader treats a last line with no newline, invalid JSON, or a wrong `line_hash` as not yet synced: it stops at that point, shows "sync incomplete", and retries. It never repairs or skips the line.
- **Why segments.** Thousands of tiny files per migration or bulk edit stress file watchers and sync providers. Segments cut the file count by about two orders of magnitude and keep the single-writer rule, so providers have nothing to merge.
- **Spike gate.** Append-to-a-file is the pattern some providers handle worst (partial uploads, conflict copies, whole-file re-upload). Before this ships, a spike runs append, rollover, and interrupted-sync cases against iCloud Drive, Dropbox, OneDrive, Google Drive, and Syncthing. If a provider fails, that segment layout falls back to one immutable file per event (the previous layout), which the reader still accepts. The matrix also covers iCloud under load with dataless eviction (stalled uploads, refused deletes, numbered duplicates). No public benchmark of small-file sync latency across these providers was found, so the spike produces the numbers. **Results ledger (D51).** Results go in `docs/spikes/catalog-sync.md` as a matrix of provider (iCloud Drive, Dropbox, OneDrive, Google Drive, Syncthing) by OS by scenario (append, rollover, interrupted sync, second-device convergence, eviction, conflict naming), each cell `not run`, `pass`, or `fail` with the fallback used. Until every provider has a row, D40 stays proposed, writers keep one file per event, and Stage 1 does not depend on the outcome. A provider with no result is unsupported for segments.
- The device ID and counters live outside the synced vault. Local event creation is serialized with the per-vault writer lock.
- Readers apply only the contiguous sequence prefix of each device. A gap shows "sync incomplete" and is retried; later events are held back, never applied out of order.
- **Restore detection.** If the catalog holds events from this device ID with a sequence above the local `last_sequence`, the device was restored from a backup. It registers under a new device ID and retires the old one, so sequence numbers and `(device_id, counter)` IDs are never reused.

### 4.3 App-only property values

- App-only property values are catalog events.
- A save carries an `app_revision`: the set of head event IDs for that `(entity_id, key)` pair, not a vault-global value. A mismatch returns a conflict.
- Concurrent heads are all preserved. The current value is the head with the greatest `(lamport, device_id)`. The conflict stays visible until a `property.resolve` event cites every competing head.
- Undo never deletes an event. Undoing an app value appends a new event that restores the earlier value, checked against the heads the original edit wrote (7.6, D98).

### 4.4 Checkpoints, pruning, and device lifecycle

- Each device checkpoints its catalog after **1,000 events or 16 MiB**, whichever comes first. One save emits one batched `identity.transition` event, so identity churn does not inflate the count.
- A checkpoint holds the resolved state, unresolved conflicts (including their head IDs, so resolutions can still cite pruned heads), the alias graph, and a vector clock. Checkpoints are ordered by vector-clock dominance, never wall time. Incomparable checkpoints are both kept and merged by the loader.
- A returning device loads the newest checkpoint before publishing new events.
- Covered event files are pruned only after every registered, non-retired device has published `device.ack` for that checkpoint.
- **Retirement.** Any device can retire another after confirmation. Retired devices no longer block pruning. A retired device that returns registers under a new ID, loads the newest checkpoint, and writes its unpublished events to a conflict report instead of publishing them.

### 4.5 Block identity

- Generated IDs are `(device_id, local_counter)`, unique across devices. They are internal and never written to Markdown (D4).
- Each ID carries a **position-independent fingerprint**: vault-relative note path, normalized heading path, Comrak node kind, normalized content hash, and occurrence rank among identical fingerprints. Text is normalized to LF line endings and NFC. Authored block anchors are excluded.
- App edits and moves preserve IDs with explicit `identity.transition` events.
- **Aliasing.** Two IDs are aliased only when their fingerprints match and identify one block in each relevant index revision, or when an identity-transition event proves the relationship. If several candidates remain, keep the IDs separate and report ambiguity. Alias edges are immutable; resolution uses their transitive closure. References are never rewritten once and forgotten.
- **External edits** cannot emit transitions. Reconciliation matches by exact fingerprint. On failure the old ID is reported as orphaned with a candidate list, and a user-confirmed relink emits a transition. The app never guesses.
- **External moves** between notes are detected as probable moves (an authored anchor or content hash gone from note A and present exactly once in note B) and offered for confirmation. They are not healed automatically (D19).
- Headings carry no authored anchors. In Markdown they are addressed by heading path; the app addresses them by generated ID (D18).

### 4.6 Transfer

- **Import.** The source vault is opened read-only and never modified. Every copied file is verified with BLAKE3 against the source. Unknown files and `.obsidian` are preserved byte-for-byte. Hidden files outside `.obsidian` are copied but not indexed. Symlinks are never followed and are recorded as skipped. A name collision never overwrites: the new file gets a suffix such as ` (imported 2)`. The final report lists copied, skipped (with reason), renamed, and mismatched files.
- **Obsidian export** contains Markdown and authored anchors only. `.notes-app/` is omitted by default.
- **Workspace backup** includes `.notes-app/` with separate options for the data model (schemas, predicates, and task statuses), the catalog, themes and rules, views, layouts, and keymap, migrations and contexts, and Yrs logs. An optional **unsaved drafts** item, off by default and part of the same backup command (D61), adds a consistent snapshot of the device-local draft store taken with SQLite's online backup API. It is listed in the manifest with the vault ID (D67) and is restored only by an explicit prompt into a vault with that ID. A restored draft whose base revision no longer matches the file on disk becomes a conflict draft shown in the three-way compare (7.6), never applied silently. `sync.json` and the index are never included. It writes a BLAKE3 manifest and verifies the result after writing.

### 4.7 Watching

- Watch these paths explicitly: `.notes-app/schemas`, `predicates.json`, `tasks.json`, `vault.json`, `catalog`, `rules`, `views`, `layouts`, `keymap.json`, `migrations`, `contexts`, `themes`, `materializations`, `yrs`. Keep ignoring all other hidden paths. `.obsidian` is preserved but not indexed.
- The app's own writes are recognized by write tokens (Appendix D) and are not treated as external edits.
- **Evicted and placeholder files (D47).** A file the sync provider has evicted can look normal to `stat` while holding no data (macOS APFS dataless files, and the equivalent recall attributes on Windows). Reading it triggers a network fetch. Before reading, the scanner checks the platform's not-downloaded flag. The first pass is metadata-only. Content reads then hydrate on demand with bounded concurrency, show a visible "downloading" state, and time out into a diagnostic, so opening a large vault never starts thousands of downloads at once. An unavailable file is not empty and not deleted: its index rows and identities are kept, and nothing is written or relinked because of it.
- **Eviction is never deletion.** A path that disappears is treated as a deletion only after the platform confirms it is gone and not merely unavailable. The same rule protects links, aliases, and block IDs.
- **Conflict copies (D51).** Files whose names match a conflict pattern are indexed as ordinary files and flagged as a probable conflict copy of the original. A name match alone never decides: the original must exist beside it and the content must differ. Shipped defaults, each to be confirmed in the spike: Dropbox `name (<user>'s conflicted copy <date>).ext`; Syncthing `name.sync-conflict-<date>-<time>-<device>.ext`; iCloud a numbered duplicate `name 2.ext`; OneDrive `name-<computer>.ext`. Google Drive has no verified rule, so it falls under the generic numbered-duplicate heuristic `name (1).ext`. The patterns are data: the device-local `sync.json` can add or remove entries (D61, D68), and an unknown pattern only reduces detection. The app offers the three-way compare (7.6). It never deletes or merges one automatically.
- **Layered sync engines.** If the vault sits under a known cloud-sync root and also carries another sync tool's marker (for example Syncthing's `.stfolder`), a first-run diagnostic warns that eviction can be propagated as deletion. Two paths that differ only by letter case are reported as a case collision.
- **Other platforms (D51).** Linux has no common placeholder flag. The scanner detects network and FUSE filesystems by type, marks them "possibly remote", and applies the same conservative path: metadata first, bounded concurrency, and a read timeout that becomes an unavailable diagnostic. The spike records per-OS results in the ledger. Mobile platforms are out of scope.
- **Windows network drives (D65).** A path is "possibly remote" when `GetDriveType` reports a remote drive (including mapped drives) or the path is a UNC path (`\\server\share`), or when the recall or cloud-files attributes are set on the file or a parent folder (OneDrive-style placeholders). A hit uses the conservative path above. A vault on a network drive is allowed, with a warning. The index and the draft store are never allowed there, because SQLite WAL needs shared memory on a single host: the app refuses the path and uses the default app-data location. Detection is confirmed per OS in the spike ledger and is not claimed for anything untested.

## 5. Milestone 1, Stage 2 — Metadata and revision-checked editing

- **In plain words.** Read properties out of notes together with the exact bytes they occupy, work out inherited values, check notes against the schemas users write, and let the inspector change a value by replacing only that value's bytes, safely. Block moves and "make portable" belong here too.
- **Build order.** `docs/build-playbook.md`, slices 2.1 to 2.11: extraction, effective values, task statuses, schemas, `SourceOffsetMap` (before any patching), the YAML writer decision, lossless patch, Host API, inspector, storage authority and move value, make portable and block moves. Migrations (5.8) and constructors (5.9) come later in W5 and W1.
- **Done when.** The test groups "Metadata and schema" and "Offsets and patching" pass. A no-op patch leaves the file byte-identical. A stale revision returns a conflict and writes nothing. The inspector, as the `record` panel, edits Markdown-backed and app-backed values. This ends Milestone 1.

### 5.1 Extraction and scopes

- **One typed table.** File, heading, block, and inline-span properties normalize into one `properties` table (Appendix A). Each row records its origin: `frontmatter`, `line` (`key:: value`), `span` (`[key:: value]` or `(key:: value)`), or `catalog` (app-only). Value types: text, number, boolean, date, datetime, link, enum, list. Rows carry the UTF-8 byte span of the value.
- **Scope tree.** The scopes are the file root and the blocks. Headings are blocks that nest by level. Other blocks hang off the nearest heading or parent list item through `parent_id`. YAML belongs to the file root. A property belongs to the block that contains it. A paragraph made only of `key:: value` lines directly after a heading attaches to that heading (D11).
- **Inline spans are not a scope.** They belong to their containing block and keep their own byte span for patching (D11).
- **Duplicates.** The same key twice in one scope (duplicate YAML keys, repeated line or span keys in one block) produces a diagnostic, marks the rows as conflicts, and yields no effective value. A conflicted scope blocks inheritance rather than falling through to a parent value (D12). YAML plus an inline value for the same key is inheritance, not a duplicate. Separate blocks are separate scopes.
- **Inheritance.** Resolve from the block up its `parent_id` chain to the file root; nearest scope wins. Each field's `merge` strategy decides how values combine: `override` (the default, nearest wins), `union` or `intersect` for lists, `min` or `max` for numbers and dates (D103). A scope with a duplicate-key conflict contributes nothing to a combining mode and carries a diagnostic, and a field with no contributing scope has no value. Appendix A defines each mode as a view. Example: `group:: [[Alpha]]` on a file or heading reaches every nested task in live queries without cluttering each line.
- **Clearing and axes.** A child scope can clear an inherited value with the sentinel `key:: !unset`. In YAML the sentinel is the quoted string `"!unset"`, so Obsidian reads it as plain text. An empty or `null` value stays an ordinary empty value, not a clear (D28). Deferred, not built (D27, D54, and Axes in depth): a schema may set `inherit_from`, an ordered list drawn from `structural` (the default: block up to file root) and the names of predicates marked `inherits: true`, such as `based_on`. After the structural chain, resolution continues through the notes those predicates reach, nearest first, up to the predicate's `max_depth`. Two supertypes giving different values for one key at the same distance is a conflict with no effective value, as in D12 (D27). Effective-property responses name the axis and the source note. Until a decision builds a second axis, `inherit_from` and `inherits` are accepted, ignored, and reported with an info diagnostic, and responses carry `axis: structural` only.
- **Storage authority.** A schema field declares `storage: markdown` or `storage: app`. If the same field is found in both stores, report a conflict instead of shadowing or merging. A field with no schema is Markdown-backed. App-only storage requires a schema declaration. Markdown-backed fields may set `placement: frontmatter` (the default at file scope) or `placement: inline`, a `key:: value` line (the default at block scope). Promote and demote are named shortcuts for the placement-only case of **move value** (below, D62): promote moves an app value into the note, demote moves a note value into the app, both at the same scope. They share one code path with the general action, so they use its journaled steps (write the destination, verify, retire the source) and its revision checks. A value present in both stores is the conflict above (D32). Two placements have no unambiguous Markdown location and are not representable: block-scope `frontmatter` and file-scope `inline`. A field declared with one gets a non-blocking diagnostic on its declaration, writes to that combination are refused, and existing text is never touched (D70).
- **Effective-property responses** include value, type, source (block or file), inheritance depth, origin, and diagnostics.
- **Scope and placement are separate (D52).** Placement says where a value is stored (Markdown or app). Scope says which entity owns it (file root or block). App values are catalog events keyed by `(entity_id, key)`, where the entity is a note or a block ID, so an app value can exist at either scope and takes part in inheritance like a Markdown value, with source `app`. A **move value** action changes scope, placement, or both. It is revision-checked and journaled in two steps: write the destination, verify that the index shows it, then retire the source. It is not atomic across stores. An interrupted run leaves both copies, which is reported as the existing storage-authority conflict, and running it again finishes the move. A move into a scope that already holds the key is rejected. A move value stays inside one note: its source and destination are scopes of the same note, so it belongs to that note's session and history (D98). Moving a value to a scope of another note is not offered in the interface, and a typed request or CLI call for it is rejected with `cross_note_move` and changes nothing. A person who wants the value in two notes sets it on the second note and clears it on the first, which are two edits in two sessions with two histories.
- **Rename and identity (D52).** A note has a catalog entity ID, minted at first index like block IDs, and app values attach to that ID, not the path. An in-app rename or move emits an identity transition, so the values follow. An external rename emits no transition (4.5). The app lists the old path's app values as orphaned, offers the probable new path (same content hash, exactly one match) for confirmation, and relinks only when the user confirms (D19).
- **Tasks** are list items with a `[ ]`-style status character. Statuses are declared in `.notes-app/tasks.json` (D15, D53): a list of `{ "char", "label", "counts" }`, where `counts` is `open`, `complete`, or `excluded` (left out of the denominator, as cancelled-style statuses usually are). When the file is absent, a code fallback applies: `x` or `X` is complete and every other character is open. A character the file does not declare counts as open and raises an info diagnostic. The inspector's task controls and `task_progress` read the same map.
- **Second axis deferred (D27).** Stage 3 builds structural inheritance only. The effective-property response already carries an `axis` field, so adding the second axis later changes no API. Until D27 is confirmed, `inherit_from` and `inherits: true` are accepted in files, ignored, and reported with an info diagnostic.

#### Properties in depth

This explains the bullets above in one place. It adds no new rules. Where it states a rule, the cited decision is the source.

- **What a property is.** A property is a named value that belongs to one scope. The roadmap names no property except the interop keys `tags` and `aliases` (D25). Every other key exists because a note, a schema, a predicate, or a rule declares it. A stored property has these parts:

| Part | Meaning |
|---|---|
| Key | The name, compared as normalized text. A schema may declare it, but an undeclared key still works as a plain Markdown-backed property. |
| Scope | The entity that owns the value: the file root or one block (D52). |
| Value and type | One of text, number, boolean, date, datetime, link, enum, or list. A schema supplies the declared type, and without one the type is read from the text. |
| Origin | Where the text is written: `frontmatter`, `line` (`key:: value`), `span` (`[key:: value]` or `(key:: value)`), or `catalog` (app-only). |
| Span | The UTF-8 byte range of the value, which patching uses (5.4, 5.5). |
| Diagnostics | Parse, duplicate, storage, type, and shape findings attached to the key. They never block a save. |

- **The four sources of a value.** An effective value can come from one of these, and the response names which one (`source`).

| Source | Where it lives | Writable | Notes |
|---|---|---|---|
| Authored | Markdown: front matter, a `key:: value` line, or an inline span | Yes | The portable source of truth. |
| App | A catalog event keyed by `(entity_id, key)` | Yes | Only for a field that declares `storage: app`. It takes part in inheritance like a Markdown value (D52). |
| Derived | A derivation rule, source `rule:<id>` | No | Virtual, never written to Markdown. An authored value for the same key wins (D29). |
| Seed default | A schema field's `default` | No | Lowest precedence, used only while the field is unasserted. Only a constructor writes it into Markdown (D34). |

- **Placement and scope are independent (D52).** Placement is the store, Markdown or app. Scope is the owner, file root or block. The valid combinations are:

| | File-root scope | Block scope |
|---|---|---|
| `frontmatter` | Yes (default at file scope) | Not representable (D70) |
| `inline` (`key:: value`) | Not representable (D70) | Yes (default at block scope) |
| `app` | Yes | Yes |

  A field declared with a non-representable combination gets a non-blocking diagnostic on its declaration, and writes to it are refused. Moving a value between scopes or placements is the journaled **move value** action, not an edit.
- **How one value is found.** For a key at a scope, the resolver follows these steps in order and stops at the first that produces a result.
  1. If the scope holds the key more than once, or holds it in both stores, the result is a conflict with no effective value, and inheritance does not fall through to a parent (D12, D32).
  2. If the scope holds exactly one value, that is the value. The sentinel `!unset` yields "no value here" and stops the search (D28).
  3. Otherwise move to the parent scope and repeat. The field's `merge` strategy decides whether a nearer value replaces the farther one (`override`) or combines with it (`union`, `intersect`, `min`, `max`).
  4. Only if the walk ended at the file root with no value, no conflict, and no `!unset`: apply a derived value for the key (D29), then the seed default (D34).
  5. Report the value with its type, source, inheritance depth, origin, and diagnostics.

  Steps 1 to 3 are the structural axis described below. Step 4 is not inheritance. An authored value always beats a derived one, including a value inherited from a parent scope, and a derived value beats a seed default (D85). A conflict or an `!unset` ends the search before step 4, so neither a derived value nor a default can fill in behind it.
- **What the schema adds.** A schema never creates a property. It describes keys, and the same Markdown is valid without it. Matching (D59) chooses which schemas apply. Per field a schema can set the type and enum, `storage`, `placement`, `merge`, `widget`, a seed `default`, `required`, `prompt` (D78), `formula`, `mirror`, and write policies. Unknown keys on a matched note stay editable as untyped text.
- **Worked example.** A note with neutral names:

```markdown
---
type: item
status: active
---

# Alpha

## Phase one
group:: [[Beta]]
status:: done

- [ ] Task one [due:: 2026-01-15]
- [ ] Task two
```

  With `status` declared `override`, the effective values are:

| Scope | Key | Value | Source and origin | Depth |
|---|---|---|---|---|
| File root | `type` | `item` | authored, `frontmatter` | 0 |
| File root | `status` | `active` | authored, `frontmatter` | 0 |
| Heading "Phase one" | `group` | `[[Beta]]` | authored, `line` | 0 |
| Heading "Phase one" | `status` | `done` | authored, `line` (overrides the root) | 0 |
| Task one | `due` | `2026-01-15` | authored, `span` | 0 |
| Task one | `group` | `[[Beta]]` | inherited from the heading | 1 |
| Task one | `status` | `done` | inherited from the heading | 1 |
| Task one | `type` | `item` | inherited from the file root | 2 |
| Task two | `due` | none | no value on this scope or above | none |

  A `[[Beta]]` value in `group` also makes an edge from this note to Beta, because it is a link-typed property (6.1). Writing `status:: !unset` on Task one would remove the inherited `done`, and the search would stop there without falling through to `active`.
- **Where each part is built.** Extraction and the effective-property response are Stage 2, along with typed controls (5.3), patching (5.5), and move value. Shapes, transitions, formulas, derivation rules, and relation edges are Stage 3. Nothing here assumes a particular key or value.

#### Axes in depth

- **What an axis is.** An axis is the path the resolver walks to look for a value when the starting scope does not hold one. An axis has four parts: a starting point, an ordered sequence of places to look, a stop rule, and a rule for combining or conflicting values. Every response carries an `axis` field so a value's origin is always explainable. The field exists now, with the value `structural`, so adding an axis changes no API (D54).
- **The structural axis (built).** It starts at the block and goes up through `parent_id` to the file root.

| Part | Rule |
|---|---|
| Starting point | The block the question is asked about, or the file root. |
| Places to look | Each ancestor scope in order: parent list item or heading, outer headings by level, the file root. |
| Stop rule | The first scope that holds the key, including a conflict or an `!unset`. |
| Combination | The field's `merge` strategy: `override`, `union`, `intersect`, `min`, or `max`. |
| Conflict | A scope with a duplicate or a two-store value stops the walk with no effective value (D12). |
| Limit | Bounded by the depth of the document, with no cycles, because scopes form a tree. |

  Because the walk stays inside one note, it needs only that note's rows. It is a query over `properties` and `parent_id`, with no link traversal.
- **A second axis (deferred, D27 and D54).** A schema may set `inherit_from`, an ordered list of axes. The names allowed are `structural` and any predicate declared with `inherits: true`. After the structural walk finds nothing, the resolver continues through the notes that the predicate reaches, nearest first, up to that predicate's `max_depth`.

| Part | Rule |
|---|---|
| Starting point | The note, after the structural walk found nothing. |
| Places to look | Notes reached through the predicate's closure, fewest hops first. Only each target note's file-root effective value counts (the same rule as D71). |
| Stop rule | The first distance at which any note holds the key. |
| Combination | The field's `merge` strategy, as for the structural axis. |
| Conflict | Two notes at the same distance with different values: no effective value and a diagnostic naming both (D27). |
| Limit | `max_depth`, the closure's cycle check, and the scan limit. |

  An example, with `inherit_from: ["structural", "based_on"]`: Alpha has `based_on:: [[Gamma]]` and no `status` anywhere in its own scopes. Gamma has `status:: new` at its file root. Alpha's effective `status` is `new`, with axis `based_on`, source Gamma, and depth 1. This is **not built**. Until a decision builds it, files that set `inherit_from` or `inherits` load, are ignored, and report an info diagnostic, so nothing breaks when it is added.
- **What stands in for it today.** `nearest("<predicate>", "key")` (D60, D71) reads the same kind of value through a predicate and returns it as a read-only formula result. Derivation rules (6.2) can set a virtual property from a condition. Neither changes how the structural walk behaves, and each shows its source.

| Need | Use | Writes to Markdown | Appears as an inherited value in the inspector |
|---|---|---|---|
| A nested scope shares a value from its heading, list item, or note | Structural axis | Only when the person edits | Yes, with depth |
| A note takes a field from a class-like note it points to | `nearest` in a formula or view field | No | As a computed value |
| A value follows from a condition on other values | Derivation rule | No | In Computed |
| A new note starts with a value already filled in | Seed default, or a constructor property | A constructor does | As a default |
| A parent summarizes its children | A formula over `structural_children` or `relational_children` | No | As a computed value |

- **What is not an axis.** Roll-ups go from children to parent, and axes go from parent to child. Relation mirrors give a note a virtual list of what points at it. Embeds show another note's text, but the values they carry belong to the note that holds the text. Seed defaults are a value source and not a place to look. Saved views and queries read effective values but never decide them.
- **Other axes people ask about (not planned).** The roadmap does not plan a folder axis, a tag axis, a vault-wide default axis, or a per-field choice of axis. Each would need a decision with its own start point, stop rule, and conflict rule, and the `axis` field and the `inherit_from` list are where it would attach. Revisit D27 only when a concrete case remains that derivations and `nearest` cannot cover (D54).
- **If the second axis is built.** The tests are the dual-axis line in the Section 10 test plan: structural before the predicate, the depth cap, a two-parent conflict at the same distance, and the axis and source named in the response. The same-distance rule and the cycle check must match `nearest` so one note cannot get different answers from the two.

### 5.2 Typed schemas

- Schemas are local JSON Schema documents (a draft 2020-12 subset) with `x-notes` annotations. An example is in Appendix B.
- **Annotation reference.** Where each `x-notes` member lives. The levels come from the sections cited, and where the text is silent they follow the Appendix B examples.

| Member | Level | Meaning |
|---|---|---|
| `match` | schema | Selectors that say which notes the schema applies to (D59). |
| `extends` | schema | Parent schemas whose fields, required lists, annotations, and formulas are inherited. |
| `shapes`, `transitions` | schema | Cross-field constraints and allowed value changes (D33). |
| `constructor` | schema | The recipe for creating a note or block (5.9). |
| `children` | schema | The predicate that `relational_children` follows (D55). |
| `inherit_from` | schema | The ordered axis list. Only `structural` is built (D27, D54). |
| `storage`, `placement` | field | Where a value is stored and how it is written (5.1). |
| `merge` | field | How values combine along an axis (5.1). |
| `widget`, `kind` | field | The inspector control, and a marker such as `link` for link-valued fields or items. |
| `prompt` | field | Render an empty slot when the field has no value (D78). |
| `formula` | field | A computed field (Stage 3). |
| `mirror` | field | Shorthand for declaring an inverse predicate (6.1). |
| `auto_link`, `canonicalize_aliases` | field | Write policies for text the app is writing. |
| `disambiguate_by` | field | Completion ranking for link fields (6.4). |
- **Matching order (D10):** property selectors first (sorted by property key, then matched value, then schema ID); then tag selectors (sorted by normalized tag, then schema ID); then folder globs (more literal path segments, then fewer wildcards, then schema ID). The selectors are declared by each schema (below), and the app names no property for matching. Distinct fields compose. For a field defined by several schemas, the first match wins and a diagnostic names the others. Required fields union across matches.
- **Match selectors (D59).** `x-notes.match` is a list of selectors, and the schema applies to a note when any one matches. A selector is one of: `{ "property": "<key>", "equals": v }`, with `in` (a list of values), `contains` (a list-valued property holds the value), or `exists` in place of `equals`; `{ "tag": "<tag>" }`, which matches that tag and its nested children, from front matter `tags` and inline `#tags`; `{ "folder": "<glob>" }`; or `{ "all": [selector, ...] }` for AND. Property selectors read the note's file-level properties and compare normalized text (NFC, trimmed, case-sensitive). The schema chooses the property key, so one vault can match on `type`, another on `kind`, and one note can match two schemas that use different keys. A schema with no `match` applies only through `extends`. A note whose property matches no schema is simply untyped. Selectors compile to typed filters, never SQL, and populate a derived schema-match table.
- **Composition.** A schema may declare `extends: [schema-id, ...]`. It takes fields, required lists, annotations, and formulas from the named schemas in order, later ones overriding earlier ones, and its own fields override all. A cycle is rejected with a diagnostic, and two parents that share an ancestor resolve that ancestor once. `extends` is separate from matching (D10): a schema applies to a note because it matches, and brings its parents with it (D32).
- **Write policies.** A field may declare `auto_link` (wrap a bare note name in `[[ ]]`) and `canonicalize_aliases` (replace an alias with the target's canonical name). Policies apply only to text the app is writing at that moment. They never rewrite existing note text.
- **Shapes (D33).** `x-notes.shapes` holds constraints across fields and notes, evaluated in Rust during indexing: `exactly_one_of`, `mutually_exclusive`, `requires_if` (a `when` expression and the fields it then requires), and `disjoint_with` (schema IDs a note may not match at the same time). Graph rules (`acyclic`, `cardinality`) live on predicates (6.1). A violation is a non-blocking diagnostic on the offending field or edge.
- **Seed defaults (D34).** A field's JSON Schema `default` is a seed default: an effective value with source `default` and the lowest precedence, used only while the field is unasserted. `!unset` clears it. The indexer never writes a default into Markdown; only a constructor (5.9) does. Derivations (6.2) are a separate mechanism and are always read-only.
- **Transitions (D33).** `x-notes.transitions` names a field and lists allowed `edges`. An edge may have a `guard` (the expression grammar, plus `diagnostic_count`) and `require_input` (fields to ask for in the same edit). The inspector and CLI disable an edge whose guard is false and show the unmet condition, and collect required inputs into one revision-checked patch. **Batches and storage (D95).** An edge's field and its `require_input` fields are written as one batch only when they all share one storage. Markdown fields go in one revision-checked patch. App fields go in one `property.set` catalog event whose payload carries every key for that entity, checked against each key's `app_revision`, so a stale head rejects the whole batch. An edge whose fields span both stores is disabled, and the inspector says which fields differ in storage. Nothing is written across stores in one step. Transitions guide the user and do not lock the file: an edit made in another tool that breaks the edge table is reported as a diagnostic and never reverted or blocked.
- **Staging.** Shapes and guards use the Stage 3 expression grammar, so they are built in Stage 3 even though they are declared in the schema.
- **Versions.** The working file in `.notes-app/schemas/` is what users edit. Each observed content hash becomes a `schema.version` event with parent hashes, and the content is stored as an immutable blob in `.versions/`. A hand edit on a device creates a version whose parent is that device's last known head.
- **Concurrent heads.** The active schema is the lexicographically smallest content hash among known leaf heads. All branches are preserved, and the conflict and active hash are shown. A resolving version cites every head. If sync leaves the working file different from the active blob, show a diagnostic with "adopt active" and "keep mine" (the latter is a resolution).
- **Validation.** Rust validates during indexing and emits inline diagnostics with source spans. Validation never blocks saves.

### 5.3 Property controls

- Typed inspector controls: enum dropdown, date picker, number (with schema ranges, for example a `minimum` of 1 and a `maximum` of 5), rating, list editor, and a fuzzy note-link selector for `link[]` fields.
- **List and link item controls (D82).** The inspector response carries, for each field, its value type and, for an array, the declared `items` schema subset: `type`, `enum`, `format`, `minimum` and `maximum`, `x-notes.widget`, and `x-notes.kind`. Schema parsing records whether a link field is a scalar (`kind: link` on the field) or a list (`kind: link` on `items`), with cardinality `one` or `many`. The list editor renders one type-aware control per item: an enum dropdown, a number box, a date picker, a toggle for booleans, text for strings, and the fuzzy note selector for link items. Items are written back with their declared type (numbers as numbers, links as `[[...]]`), and items the person did not touch keep their original text (5.5). An `items` schema the editor cannot render (objects, nested arrays, `oneOf`) is shown read-only with an "Edit in source" action. Values are never coerced to text, and there is no raw JSON editor.
- The inspector shows inherited values with their source and depth, plus an "override here" action that writes at the current scope.
- **Tiers (D43).** Direct values (set on this scope) come first with full controls. Inherited and derived values follow in a muted, collapsed-by-default group once there are more than five, each with a source pill (the scope or rule it came from) and the override action. Optional schema fields with no value are not rendered as empty inputs; one "Add property" control lists them. The inspector itself names no property.
- **Empty slots (D78).** The converse also holds. When a schema matches, every field that is in its `required` list (after composition, 5.2) or carries `x-notes.prompt: true` and has no effective value renders at once as an empty slot input in the direct tier, in schema order, with the field's typed control. The slots are one tab sequence, so Tab moves from slot to slot without a pointer, and Enter or leaving a filled slot writes through the normal patch path. So assigning a value that makes a schema match scaffolds the blank slots to fill in. Details:
  - A field that has any effective value (direct, inherited, derived, or a seed default, D34) is not an empty slot. It shows in its usual tier. An inherited or default value can be overridden from there.
  - A slot is interface only. Nothing is written for it, so an empty slot leaves the Markdown unchanged and no placeholder text is stored. Clearing a value returns its slot.
  - A slot appears only at a scope where the field's declared placement is representable (D70). A field declared at another scope shows its slot there.
  - A skipped required slot never blocks a save. It keeps its existing non-blocking diagnostic, and `prompt` adds none. A `prompt` field that is not required is a suggestion and produces no diagnostic.
  - Fields that several schemas define follow the first-match rule (5.2), so one field gives one slot. Computed and formula fields never render as slots.
  - Slots take focus only on explicit request, such as the "Fill in properties" command, so opening a note never moves the cursor out of the editor.
- **Scope breadcrumb.** The inspector header shows the scope chain (file, heading path, block). Selecting a segment moves the inspector to that scope.
- Board status pills and similar controls use the same patch path.
- **Where the inspector lives in Stage 2 (D83).** The inspector is the `record` panel of D31, not a special case. The in-code fallback layout has three panels: the editor, the file tree, and a `record` panel that follows focus. Stage 2 builds the panel renderer and a minimal fixed host for these three kinds, so the inspector ships with Milestone 1 and needs neither W1 nor a temporary host. W1 adds declared layout files, splits, moves, and the other panel kinds, and it reuses the same `record` renderer.

### 5.4 SourceOffsetMap

- One revision-scoped mapping between CodeMirror positions (UTF-16 code units in an LF-normalized document) and Rust source spans (UTF-8 byte offsets). It is built from the exact bytes of the source revision. It rejects offsets that are not character boundaries or that fall inside a CRLF pair.
- A per-line terminator table (LF, CRLF, CR) handles uniform and mixed line endings. Edits preserve the terminators of untouched lines. Newly inserted line breaks use the file's dominant ending (LF on a tie). **Normalize line endings to LF** stays available as an explicit, revision-checked action (D13).
- A UTF-8 BOM is recorded: the editor document excludes it, byte spans include it, and saves preserve it. Invalid UTF-8 opens read-only with a diagnostic and is never decoded lossily.
- The map is immutable per revision and never edited in place. An edit is translated against the current revision's map, applied to the Rust buffer, and the save or session step returns a new revision with a new map, built off the typing path when it is large. A ChangeSet that spans or inserts line breaks therefore cannot corrupt later offsets.
- Normalizing to LF is never automatic and is not nudged on import or first edit (D13, D41). A file keeps the endings it has until the user runs the explicit action.
- Rust-derived spans plus the Markdown file revision are required for portable property and block patches. App-only changes use their own `app_revision`.

### 5.5 Lossless patching

- Patch kinds: `property.value`, `property.add`, `property.remove`, and `task.toggle` (the status character only).
- A patch replaces only the target value bytes. YAML comments, key order, spacing, blank lines, and unrelated prose are untouched. If the existing formatting cannot be patched safely, reject with an explanation instead of rewriting surrounding text.
- **YAML library (D46).** `serde_yaml` is archived and `yaml-rust` is unmaintained, so neither is used to write front matter. Stage 2 picks a lossless parser, or a small purpose-built span finder, by running a corpus: a no-op patch and a value patch must preserve comments, blank lines, quoting, flow style, key order, anchors and aliases, and custom tags. The candidates (`yaml-edit`, `noyalib`, `oneyaml`, `yamlpath` with `yamlpatch`) are young, and none documents tag handling. The `!unset` sentinel is the quoted string `"!unset"` (D28), so no YAML tag is required, but real vaults contain tags and they must survive.
- A patch names a stable ID and the expected revision; Rust resolves the byte span from the current index. A stale revision surfaces as a conflict.
- In Milestone 1, property controls on a note with unsaved editor text are disabled with a "Save first" hint. They never patch underneath the editor. In Stage 4, inspector edits become session transactions (D22), and app-only values and moves between stores join undo as described in 7.6 (D98).

### 5.6 Make portable

- **Make portable** writes a deterministic anchor and accepts no custom name. The anchor is 8 lowercase base32 characters (`a-z2-7`) derived from BLAKE3 of the block fingerprint. Devices with the same fingerprint produce the same anchor.
- **Collisions.** If the derived anchor already exists on a different block in the note, re-derive with an incrementing collision counter in the hash input until unique.
- **Placement.** For paragraphs, list items, and tasks, append ` ^id` to the block's last line. For quotes, callouts, tables, and code fences, put `^id` on its own line after the block, separated by blank lines. Headings cannot carry anchors (D18).
- **Commit protocol.** The revision-checked Markdown write is the commit point. After it succeeds, append the alias event. If the patch fails its revision check, write no alias.
- **Recovery.** On startup or indexing, recover a missing alias event by recomputing the derived anchor for each known block fingerprint in the note and matching it to an unlinked authored anchor. If the block changed in the meantime, the anchor stays a plain authored anchor and the unlinked alias is reported.
- Embedding a block writes (or reuses) its anchor as part of the embed insertion (D4).

### 5.7 Block moves and link healing

- **Move operation.** Dragging a block to another note (or "Move block to…") carries its `^block-id` anchor with it. The core:
  1. plans the move and lists every referrer of `[[Src#^id]]` and `![[Src#^id]]`;
  2. records intent in the local journal with the expected revision of the source, destination, and each referrer;
  3. writes the destination with the block and its anchor (**the commit point**);
  4. rewrites referrers with revision-checked writes;
  5. removes the block from the source;
  6. appends the owner-change `identity.transition` event and clears the journal.
- **Crash recovery** rolls forward from the journal. If a revision changed since planning, the move is shown as incomplete. Data is never lost: the worst case is a block present in both notes. A failure before the commit point changes nothing.
- **Resolution.** The index updates the block's `file_id` as soon as the destination write is indexed, so every reference by ID resolves to the new note immediately (see `block_resolution` in Appendix A). The referrer rewrite then makes the Markdown correct for other tools. Blocks without an authored anchor have no Markdown references to rewrite.
- **Extract to a new note (D80).** A variant of the move whose destination is a new note and whose source keeps an embed in place. It is specified with the constructors in 5.9 and built with them.

### 5.8 Migrations

Built after Milestone 1, in W5 (D75); listed here because migrations share the patch path.

- **Spec.** `.notes-app/migrations/*.json` holds an ordered list of steps: `rename_predicate`, `rename_field`, `remap_value` (old values to new for a field), `split_slot` (turn a text field into typed links), and `change_storage` (`frontmatter`, `inline`, or `app`). Run it from the app or with `notes migrate <id>` (W5).
- **Dry run first.** Every run starts with a deterministic plan: the affected files, the exact byte-span patches, the matching edits to schema and predicate files, and files that cannot be changed (a dirty open note, an external lock, mixed line endings that cannot be preserved). Nothing is written until the user accepts the plan.
- **Execution.** Each file is patched with a revision check and BLAKE3 verification, using the local journal pattern from 5.7 so an interrupted run resumes or rolls back. A run is atomic per file, not across files: skipped files are listed and the command exits non-zero. A `migration.apply` catalog event records the migration ID, a hash of its spec, and the result, so it is not applied twice and other devices can see it ran (D35).
- **Scope.** Migrations change declared names and values in note text and app storage. They never delete a note and never change prose.

### 5.9 Constructors

Built after Milestone 1, in W1 (D75), because their triggers are editor and workspace interactions.

- **Spec.** `x-notes.constructor` has `path` (a template such as `Entries/{{slug}}.md`), `properties` (initial values, including whatever the schema's match rule needs), and `body` (a Markdown skeleton). Templates substitute `{{slug}}`, `{{title}}`, and `{{property}}` values literally and run no code (D37).
- **Triggers.** Clicking an unresolved link, the command palette, `/instantiate <schema>` in the editor, or the extract command below. A constructor may instead target a heading block inside the active note: the skeleton is inserted as a child block with a revision-checked patch.
- **Schema hint from a predicate (D79).** A trigger may pass a schema hint, an ordered list of schema IDs. Clicking an unresolved link that is the value of a declared predicate passes that predicate's `range` list (6.1). This covers an authored property (`predicate:: [[Target]]`) and a link inside a promoted scope (D39), where the predicate is the one whose edge the link became. A link that yields edges for several predicates passes their ranges joined in registry order without repeats. A link with no predicate, or a predicate with no `range`, passes no hint.
  - Only schemas that declare `x-notes.constructor` are candidates. If the hint leaves exactly one, it is pre-selected, and the person confirms or changes it. If it leaves several, the picker lists those first in hint order and pre-selects none. If it leaves none, the picker shows every constructor schema, and with no constructor schemas the unresolved link creates a plain note as before.
  - A hint changes only what the picker offers. It never creates a note silently, writes no property by itself, and the link text is untouched. The new note gets whatever its constructor's `properties` say, and that is what makes it satisfy the `range` check. A constructor whose properties would not match the range schema is still allowed, and the range diagnostic then appears as usual.
  - The unresolved edge already records its predicate and origin (6.1), so the hint needs no extra index data. Triggers from the palette or `/instantiate` pass no hint.
- **Extract block to note (D80).** The command `block.extract_to_note` (palette and block context menu; people bind keys through `keymap.json`) turns a block in the active note into a standalone note and leaves an embed behind. It reuses the move machinery of 5.7 with a constructor as the destination:
  1. **Choose.** The target is the heading block or other block at the cursor, with its descendants. The person confirms a title (a heading's text by default, otherwise the block's first line) and a schema, or "none" for a plain note. The destination path comes from the constructor template or, for none, the source note's folder, with the usual no-overwrite rule below.
  2. **Plan and preview.** The core lists the referrers of every anchor and heading link that points into the extracted subtree, any same-note links inside it that will need a note name, inherited values from ancestor scopes (5.1) that the new note will no longer inherit, and links that were promoted edges only because of an ancestor scope (D39). The person sees this list before commit. A "carry over" option writes selected inherited values as properties of the new note, and nothing is copied by default.
  3. **Create (the commit point).** The new note is written with the constructor's skeleton, then the extracted content verbatim. Properties authored on the extracted block itself become file-level properties of the new note, placed as the schema declares (D70). For a heading, the heading line becomes the title and is not repeated, and descendant heading levels shift so the extracted level becomes the top. Block anchors in the subtree move with it. Blocks without an anchor get new IDs through the normal catalog path.
  4. **Heal.** Referrers of the moved anchors are rewritten to point into the new note exactly as in 5.7. Two further rewrites are specific to extraction and are not part of a plain move. Links by heading path into the extracted subtree are redirected to the new note (headings carry no anchors, D18). Same-note links inside the extracted text are rewritten to name the source note, so they keep resolving.
  5. **Replace.** In the source, the content becomes `![[New Title]]`. A heading block keeps its own heading line and the embed replaces what was under it, so outline entries and `[[Source#Heading]]` links stay valid. Any other block is replaced by the embed. If the source is open, the replacement goes through its session as one transaction.
  6. Records the identity events (D52) and clears the journal.
  - Crash recovery, failure before the commit point, stale-revision handling, and the worst case (the content present in both notes) are exactly those of 5.7. An extraction spans several files, so it is not one editor undo step. The preview is the safeguard, and a person can turn it off for a schema they trust.
  - Embeds are not promoted (6.1), so a promoted edge that came from the source's own scope can be lost on extraction. The preview names it, and the new note can declare its own scope if the person wants it back.
- **Safety.** Paths are normalized, must stay inside the vault, and never overwrite: an existing path gets a numeric suffix or a prompt. Missing folders are created. The schema's seed defaults (D34) are written into the new note here and nowhere else. Block IDs are minted by the normal catalog path after the file is written, so a skeleton carries no generated IDs.

## 6. Stage 3 — Typed queries, formulas, and relations

- **In plain words.** Let users write small formulas and saved views. The core turns them into safe, parameterized queries over the index. The UI sends typed requests and gets rows back; it never sends SQL or formula text to be run.
- **Build order.** `docs/build-playbook.md`, slices 3.1 to 3.10: expression parser and checker, compile to SQLite, index caches, predicates, collections and metrics, shapes and guards, derivation rules, saved views and live queries, link disambiguation, benchmarks.
- **Done when.** The test group "Formulas" passes. Every cache table equals its oracle (the Appendix A view, or the named code oracle, D104) on the sample vault and on random edits, run with at least two predicate keys. Exceeding a limit gives a diagnostic and `null`, never a partial value.

- **Expression language.** Formulas use a bounded expression syntax, never SQL (D3). They compile to parameterized SQLite over the derived views in Appendix A. Schema-provided SQL is never executed. The renderer sends typed filters and formula IDs, never SQL.
- **Grammar.**
  - Literals, `property("key")`, `backlink_count`, `in_degree`, `diagnostic_count`, arithmetic, comparisons, boolean operators, parentheses.
  - Functions: `min`, `max`, `coalesce` (first non-null), lazy `if(condition, then, else)` (boolean condition, compatible branch types), `today()`, `days_between(a, b)` for dates (D21), and `nearest("<predicate>", "key")` (D60).
  - Collections: `count(structural_children where expr)`, `count(incoming("<predicate>") where expr)`, `count(outgoing("<predicate>") where expr)`, `count(tasks where expr)`, plus `structural_child_count`, `incoming_count("<predicate>")`, `outgoing_count("<predicate>")`, `task_count`, `completed_task_count`, and `task_progress`. `relational_children` and `relational_child_count` are shorthands that a schema binds with `x-notes.children` (D55).
- **Collections.** `structural_children` are child blocks in the same note. `relational_children` are the notes that point at the current note through the predicate its schema names in `x-notes.children` (D55); the app has no default predicate for this. `incoming(p)` and `outgoing(p)` are the one-hop collections for any declared predicate `p`. Inside a filter, `property("key")` reads the candidate's effective properties: block properties for structural children, note properties for relational children, task properties for tasks. At note scope, `tasks` means all tasks in the note; at block scope, tasks in that block's subtree.
- **`nearest` (D60).** `nearest("<predicate>", "key")` returns the effective value of `key` from the closest note reached through the predicate's closure (`ancestors`, fewest hops first) that has one. If several notes at the same distance have different values it returns `null` with a conflict diagnostic naming them, and if they agree it returns that value. It is bounded by the predicate's `max_depth` and the scan limit, reads file-level effective properties, and is read-only. It works in formulas, derivation rules, and view fields, and the existing cycle check covers it. It gives class-like value inheritance field by field and visibly, without a second inheritance axis. What counts as "has a value" is fixed by D71: file-root authored Markdown and app values, derived values (D29) and virtual relation mirrors count, and block-scope values never do. A seed default (D34) does not, because it is not asserted, so a default can never stop the walk at the nearest note.
- **Closure collections.** `ancestors(predicate)`, `descendants(predicate)`, and `related(predicate)` follow a declared predicate (6.1), bounded by its `max_depth`. They work wherever `structural_children` does, together with `any(collection where expr)`, `all(collection where expr)`, and `is_empty(property("key"))`. The same limits apply.
- **Metrics.** `backlink_count` is the number of unique other notes with prose links or embeds to the note; self-links are excluded (D20). `in_degree` counts incoming typed relation-property edges. `task_progress` is completed divided by counted tasks and returns `null` when there are none. That empty-rollup diagnostic is `info` severity and hidden by default, so large tables are not flooded. `diagnostic_count` is the number of warning-or-worse diagnostics on the note's own scopes (file root and blocks), from parsing, schema validation, shapes, and storage checks. It never includes diagnostics produced by evaluating a formula or a transition guard, so a guard cannot depend on itself, and the cycle check treats it as a leaf. When a shape condition (`requires_if`) is evaluated, the count also leaves out every shape diagnostic, so a condition cannot depend on its own result; shape diagnostics still count everywhere else, including views, formulas and guards (D74).
- **Null and errors.** Missing values propagate as `null`; filters keep only `true`. Non-numeric arithmetic or `min`/`max` operands, incompatible types, and division by zero return `null` with a diagnostic. **Unavailable names (D55).** A name that cannot resolve (an undeclared predicate ID, `relational_children` with no `x-notes.children`, an unknown metric) is a compile-time error reported once on the schema or view that holds the expression, and every cell that uses it is `null` without a per-cell diagnostic. A declared predicate with no edges yields zero or an empty collection, not an unavailable value. A value that is unavailable only because the index or a cache is still building is `null` with an info diagnostic and refreshes through the live-query delta.
- **Cycles.** Detect recursive evaluation with an `(entity_id, property_key)` stack, where the entity is a note or a block. A block-level rollup over child blocks of the same key is not a cycle.
- **Limits.** 4,096-byte expression, 128 AST nodes, depth 16, four nested collection filters. The 10,000-row limit is the maximum number of candidate rows a single filter may scan for one result cell. Exceeding it makes that cell `null` with a diagnostic; it is never a partial value. Queries stream and are not capped by this limit. Whole-query limits are set after profiling (D14).
- **Index caches (D42).** SQLite cannot push a filter into a recursive CTE or a window-function view, so a table view over a large vault would materialize everything first. The indexer therefore maintains real tables on the single writer thread, in the same transaction as the parse: a `block_ancestry` closure table, an `effective_properties` cache, a relation closure (bounded by each predicate's `max_depth`), and promoted edges (6.1). The Appendix A views stay as the reference definition and as the test oracle where one exists, and three caches use a named code oracle instead (D104): a regression test compares each cache with its oracle on the sample vault and on a randomized fixture after incremental updates. Text and tag search use an FTS5 table, not the `properties` rows. All of it is derived and rebuildable. Stage 2 benchmarks decide which caches are needed first; none changes a stored format. No public numbers compare closure tables with the property-row layout on large SQLite datasets, or confirm that an outer filter reaches the base tables through a recursive CTE, so the benchmark uses fixtures at 50 thousand, 500 thousand, and multi-million rows and checks `EXPLAIN QUERY PLAN` for the filter placement.
- **Cache refresh cost (D58).** On an edge change the writer recomputes only the nodes that can reach, or be reached from, the changed edge within the predicate's `max_depth`, in the same transaction. The Stage 3 benchmark records the full rebuild time, the incremental time per edit at depths 3, 12, and 32, a bulk import and a migration touching 10 thousand edges, and the writer thread's transaction latency during each. The result decides whether a predicate's closure is kept eagerly or computed lazily on read (marked stale, bounded query). No target is set until hardware fixtures exist. The renderer never waits on a refresh: affected rows show a refreshing state.
- **Relation mirrors.** A schema field can declare `mirror: "children"`. Note A with `parent:: [[Alpha]]` makes `Alpha` expose a virtual `children` property. Formulas reach it as `incoming("parent")`, or as `relational_children` when the schema declares `x-notes.children: "parent"`. `parent` is the example's own property name, not a name the app knows. Writing the reciprocal link into Markdown frontmatter requires an explicit edit.
- **Rollups and views.** Virtual rollups (`task_progress`, `backlink_count`) and mirrors are SQLite views and compiled formulas (Appendix A). They never touch the `.md` file.
- **Typed Host APIs.** Tauri exposes typed commands and events; SolidJS uses generated bindings. Effective-property responses carry value, type, source, depth, and diagnostics. Live-query subscriptions accept typed filters and formula IDs and return row deltas.

### 6.1 Predicates

- **Registry.** `.notes-app/predicates.json` declares link-type properties by name. Each entry may set `inverse`, `symmetric`, `transitive` (with `max_depth`, default 12, hard cap 32), `acyclic`, `cardinality` (`one` or `many`), `inherits` (offers the predicate as an inheritance axis, 5.1), and `domain` and `range` as lists of schema IDs. A schema ID means "the note matches this schema" (D26). Appendix B has an example.
- **Effects.** An inverse or symmetric predicate adds virtual rows to the SQLite relation views, and nothing is written into Markdown unless the user edits it. Transitive closure uses a bounded recursive query, or the maintained relation closure table (6, D42) when the benchmark requires it. A broken `acyclic`, `cardinality`, `domain`, or `range` yields a non-blocking diagnostic with the source span.
- **Undeclared links.** A link property with no entry is a plain relation: incoming links are listed under the same property name. No predicate is required for anything to work.
- **`mirror`.** The schema-level `mirror` annotation stays as shorthand for declaring an inverse.
- **Link promotion (D39).** A predicate may declare `promote`, a list of scope selectors. A selector is either a `where` expression over the effective properties of the block that holds a link (so a property on a heading reaches its whole subtree by inheritance, 5.1) or a `heading` name matched against the enclosing headings. Every prose `[[wikilink]]` inside a matching scope becomes an edge of that predicate from the note to the link target, and the inverse is projected as usual. Links elsewhere in the note stay ordinary mentions. Embeds, code, and the text of embedded slices are not promoted, because a link belongs to the note that holds its text. One link may match several predicates and yields one edge for each.
- **Promoted edges are virtual.** Promotion only reads. It never writes or rewrites prose. Each edge records origin `promoted`, the block, and the link's byte span, so the inspector can show where it came from and jump to it. If the same target is also written as an authored property, the two merge into one edge that lists both origins. Promoted edges count toward `in_degree`, closure, and the `acyclic` and `cardinality` checks, and a violation is reported on the link's span. An unresolved target appears as an unresolved edge, which a constructor (5.9) can fill, with the predicate's `range` offered as the schema hint (D79). Example, with a predicate that declares `promote: [{ "where": "property(\"role\") == \"summary\"" }]`:

```markdown
## Summary
role:: summary

A group made up of [[Beta]] and [[Gamma]].

## Background

See also [[Delta]].
```

  The two links under Summary become edges of the declared predicate. The link under Background stays a mention.

### 6.2 Derivation rules

- **Shape.** `rules/*.toml` may hold `[[derive]]` entries beside the visual rules. `when` uses the same expression grammar, and may read at most two relation hops. `set` lists literal key/value pairs. The result is a virtual property with source `rule:<id>`.
- **Behavior.** Derived values are read-only. They appear in the inspector under Computed, and queries, views, and visual rules can use them. They are never written to Markdown. An authored value for the same key always wins, whether it is set on the note itself or inherited from a parent scope (D85), with an info diagnostic. Two rules deriving the same key with different values is a conflict with no effective value (D29).
- **Safety.** No SQL, the formula limits, and a cycle check over the rule dependency graph. Rules in a cycle are disabled with a diagnostic naming them.
- **Errors (D64).** A rule that cannot compile (grammar, an unknown name, a limit, a cycle) is reported once as an `error` diagnostic on the rule file, with the file and line, and appears in the Problems view and the rule editor. It is never repeated on notes, and the rule yields no values. A rule that compiles but fails on one note (a type error, division by zero) yields no derived value for that note and a `warning` on that note, attached to the key and tagged `rule:<id>`. The inspector's Computed section shows the failed rule and the reason. Repeated failures of one rule across many notes are summarized by count in the Problems view.

### 6.3 Saved views

- **Spec.** `.notes-app/views/*.json` holds `id`, `name`, `kind` (`table`, `list`, `board`, `tree`, `graph`), `source` (the focused note, or notes or blocks matched by schema, folder, tag, or an expression), `fields` (each entry a property key, a formula ID, or an intrinsic field written `{ "file": "name" }`, `{ "file": "path" }`, or `{ "file": "modified" }`, D96, D97), `sort`, `group_by`, kind options (a board's column field; a tree's predicate, direction, and depth; a graph's edge predicates), and `rules` (visual rule IDs). The spec compiles to typed filters and formula IDs, never SQL.
- **Write-backs.** `on_drop` (for example `{ "set": "status" }`) and `on_connect` turn a drag into a property patch through the same revision-checked path as the inspector (5.5). A stale revision conflicts. The view has no write path of its own (D30).
- **`on_connect` (D56).** It applies to views that draw edges (graph, tree, and board cards with links). Dragging from A to B writes an edge from A to B: a link to B in A's property named by the predicate, at the scope of the dragged node (a note, or a block). `on_connect` is `{ "predicate": "<id>" }` for a fixed predicate or `{ "prompt_predicates": [ids] }` to ask, and a one-entry list skips the prompt. A tree view defaults to its own predicate. The write goes to the drag origin; to author the edge from the other end, drag the other way. If the property is app-stored (`storage: app`), the write is a catalog event instead of a Markdown patch. Domain, range, and cardinality are checked first and shown as a non-blocking warning, since validation never blocks. A `cardinality: one` predicate that already has a value asks before replacing it, in two steps (D63): the first request returns `confirmation_required` with the existing value and its revision and writes nothing; after the user confirms, the same request is sent again with `replace_of` set to that existing value. The core rejects it as a conflict if the current value differs. The core keeps no pending state, and the CLI uses `--replace`. A bare replace flag is not accepted, because a stale view could overwrite a changed value. A symmetric or inverse predicate writes once, and the other direction is projected.
- **Tree roots and parents (D90, D91).** A tree view's root is the reference note of its panel (W1), and a note with several parents is drawn once at its shallowest depth with an "also under N" marker. Both are specified under W1.
- **Default fields of an in-memory view (D96).** A `list` or `table` panel (D84) has no saved `fields`, so the app derives them from the panel's rows and declarations. No property name is built in. Only three **intrinsic fields** exist, and they come from the file, not from any declaration: `name` (the file name without its extension), `path` (the vault-relative path), and `modified` (D97, the file's modified time as the filesystem reports it). They are read-only, cannot collide with a property key because they are written as `{ "file": "<name>" }`, and the list grows only by a recorded decision. In-memory views over notes get these defaults:
  - **`list`:** one column, `{ "file": "name" }`. The row shows its `path` as secondary text, which is part of how the row is drawn and not a second field. `modified` is not in the list default, but a person can add it from the column menu.
  - **`table`:** `{ "file": "name" }`, `{ "file": "path" }`, and `{ "file": "modified" }`, then up to four property columns when exactly one schema applies to every row (D59). Those are that schema's properties, required ones first and then the rest, each group in schema order, skipping properties whose value type is an object or a list of objects, because a cell cannot show them. When no schema applies to every row, or more than one does, the table shows only the three intrinsic columns. The column menu in the header lists every declared property for the rows, so the person adds more.
  - **Sort:** `name` ascending (case-insensitive, NFC), then `path`. There is no grouping.
  - **Blocks:** a panel whose source yields blocks is a saved view (D84), so it has its own `fields` and gets no default.
  - **Save as view** writes the columns as they were at that moment, as an explicit `fields` list. The saved view does not change when a schema later does.
  - **Changes before saving (D100).** Adding, removing, or reordering a column and changing the sort are kept for that panel on that device, across restarts, in workspace state. They are not written to any synced file until Save as view, and Save as view leaves the panel and its local change as they are. Reset columns removes the local change.
  - **`modified` (D97).** It is the file's modified time from the filesystem, stored in `files.modified` as whole milliseconds since the Unix epoch in UTC, taken from the file stat made when the indexer reads the file. It is refreshed whenever the file is reindexed or its stat changes, including a change that leaves the content hash the same. It is not the time of the last edit by a person. Sync providers, git checkouts, and restores can reset it, and the app does not try to correct that. It is shown in the person's local time zone, sorts as a number, and is read-only. A missing or unreadable stat gives an empty value that sorts last, with no diagnostic, because the file itself is fine. There is no `created` field, because creation time is lost in more situations and no cross-platform source is reliable.
- **Where they appear.** Any panel can show a view (W1). A `list` or `table` panel is an in-memory view of its source (D84). A fenced `view` block inside a note draws a view in place (D99). Opening a folder, tag, or search with no saved view generates one in memory, and "Save as view" writes the file. The graph kind is drawn by W6.
- **View blocks (D99).** A fenced code block whose info string is `view` draws a view inside the note, and the Markdown stays unchanged. Its body is one of two things.
  - **A saved view's ID** alone on one line, which draws that view from `.notes-app/views/`. An ID that does not exist draws a placeholder with a diagnostic.
  - **An inline spec,** a JSON object. It needs only `kind` and `source`. It has no `id`, because nothing else can refer to it, and no `name` is required, though a `name` is shown as the block's caption. A member the spec leaves out takes the same default as an in-memory view (D96): `fields`, and `sort` of name then path. A kind option with no sensible default (a board's column field, a graph's edge predicates) is required, and a block that lacks one draws a placeholder naming it. An `id` in an inline spec is ignored with an info diagnostic that says to put a saved view's ID in the block instead. Save as view on a block writes a file with a generated ID and leaves the block as it is.
  - **Reference note.** In a view block, `"focus"` and a tree view's root mean the note that contains the block, not the note that has focus, so the block draws the same rows wherever the note is shown. A block whose source is a folder or a tag does not use a reference note.
  - **Where it draws.** In every place the app draws a note's content. In Live Preview it is a block widget from the decoration state field (7.5), interactive, and its write-backs use the patcher (D30). While the cursor is inside the fence, the source shows (D6). In a transclusion (7.3) it draws as the same widget and is interactive when the mirror is live and static when the mirror is static. In a hover preview it is static and read-only, shows at most the first 20 rows, and says how many more there are. Rows are notes and their fields, never other notes' text, so a view block cannot embed itself and creates no cycle.
  - **Where it does not draw.** Outside the app. Other Markdown tools see an ordinary code block, and Obsidian export (4.6) writes the Markdown as it is, with `.notes-app/` omitted, so a saved view's ID would not resolve there. The roadmap plans no rendered-HTML output. Adding one would need its own decision on how a view's rows are frozen into it.
  - **Local changes.** A view block has no saved local state. Sorting by a header in the widget lasts for the session. To change the block, edit its spec, or save it as a view and use the ID.

### 6.4 Link disambiguation

- **Policy.** A link-type field may set `disambiguate_by`, a list of property keys such as `["group", "based_on"]`. While completing `[[Al`, candidates whose values for those keys match the current note's values rank first.
- **No silent re-pointing (D36).** Bare-name link resolution follows the rules other Markdown tools use, so a vault resolves the same everywhere. `disambiguate_by` changes only completion ranking and the suggestion offered for an ambiguous link. Picking a candidate writes the link form that is unambiguous in other tools (the full note name or path).
- **Diagnostics.** A bare link that matches several notes is reported as ambiguous, with a fix that offers the candidates. Alias collisions follow the pair rule below. These are note aliases from frontmatter, not block aliases.
- **Alias links (D57).** A bare `[[X]]` resolves by file name or path, as other Markdown tools resolve it. An alias is not a link target. If `[[X]]` matches no file and exactly one note declares alias X, the link stays unresolved and gets a fix to use `[[Target|X]]`. Completion lists aliases and inserts that piped form, which is also what `canonicalize_aliases` writes. When a file name equals another note's alias, the file name wins and the alias still completes.
- **Collisions across policies (D57).** Notes A and B share an alias. Each candidate's completion label uses its own schema's `disambiguate_by` keys. The pair is distinguishable when some key declared by either schema has a value on both notes and the values differ. Otherwise both notes get an alias-collision diagnostic that names the keys compared. If neither schema declares keys, any identical alias collides. The rule is symmetric and evaluated per pair, so changing one schema's keys only changes pairs that include its notes.

## 7. Stage 4 — CodeMirror sessions, live mirrors, and Live Preview

- **In plain words.** Each open note gets one editing session that every view of it shares: the text, the revision, and the undo history. A spike proves the idea first. After the spike come Live Preview, mirrors of single blocks inside other notes, handling of outside changes, and undo that spans the Markdown and the catalog.
- **Build order.** `docs/build-playbook.md`, slices 4.0 to 4.6. 4.0 is the spike (7.1). Continue past it only if every criterion there is met.
- **Done when.** The spike criteria in 7.1 are met, per platform (D107). The test group "Editor and live mirrors" passes. Edits in a mirror save only the note the mirror shows.

### 7.1 Spike (gate)

Before building the rest of the stage, prototype two views of one note, one block slice, one nested cross-note embed, and the slice-split validation. Continue only when:

- changes and saves converge;
- selections remain usable;
- shared undo works;
- external changes follow the conflict rules in 7.6;
- the slice-split check meets its latency target (measure the WASM validator and the IPC alternative; D16);
- typing in a large note (about 10,000 words) holds the frame budget with debounced `LiveDoc` sync, and, if it does not, with incremental reparse (7.2);
- a dashboard of 50 mirrored blocks scrolls without layout thrash under static-until-focus mounting, and the handoff from static to live keeps the caret, selection, and IME state (7.3);
- the decoration and IME behaviors of 7.5 each have their own result (D23, decorations part; the styling part is the W2a probe, D102): block widgets, embeds, math, tables, and folds come from a `StateField` and keep scroll position and measured heights stable; inline replaced markers are in `atomicRanges` and the cursor skips them; the composing line's decorations do not change during IME composition; a mode toggle waits for the composition to commit; a cancelled composition leaves the committed text intact. Each is recorded as `pass`, `fail`, or `not run`, so a partial result names the items still open;
- the WASM Comrak build's size and parse time are measured on a corpus next to `@lezer/markdown`, since no public numbers were found. Lezer is not a substitute: it emits a flat block sequence without heading sections.

**Results are per platform (D107).** The spike report records each criterion for each platform: macOS (WKWebView), Windows (WebView2), and Linux (WebKitGTK). A cell is `not run`, `pass`, `fail`, or `partial`, and `partial` carries a note saying what was and was not covered. The IME items are `pass` only with a real input method on that platform, and a simulated composition is `partial`. The gate is passed on a platform when every cell for it is `pass`. Until the Windows and Linux cells are run, Stage 4 results are claimed for the platforms that passed, and the others are not claimed.

### 7.2 Sessions

- CodeMirror 6 with `@lezer/markdown` is the editor engine for note panes, transclusions, and later the canvas editor. Markdown text stays the document source.
- **One canonical source session per note**, keyed by the vault ID and the note's catalog entity ID (D52, D67). A file that is not yet indexed uses the vault ID plus its path until its ID is minted. An in-app rename keeps the ID through its identity transition, so the session continues. An external rename detaches the session, which keeps its draft and shows the file as missing until the user confirms the relink (5.1). The session owns the revision, the ChangeSet stream, and shared undo/redo history. Each pane or embed has its own `EditorView` state; selection and viewport are per view.
- The outer editor binds to its host note's session. Each transclusion binds to the target note's session, including nested ones. Edits inside Note B's embed in Note A save Note B only, with Note B's own revision and atomic save.
- Sessions emit ChangeSets tagged with source note and origin, so a Yrs source can replace the session source later (W7).
- **Live parse.** The core keeps a `LiveDoc` per open session, fed by the ChangeSet stream through `SourceOffsetMap`, and reparses with Comrak. It returns live block ranges tagged with the session revision; the UI discards stale responses. The SQLite index stays derived from saved files.
- **Cost control (D44).** The slice-split check runs on the target slice only, synchronously, because the slice is small. The full-note `LiveDoc` sync is debounced (about 150 ms of idle, tuned in the spike) and coalesces ChangeSets. If profiling shows that is not enough, `LiveDoc` may reparse only the dirtied top-level blocks and shift the offsets of the rest. That is allowed only with conservative boundaries (a change that touches a fence, a list, a table, a blockquote, a link reference definition, or front matter reparses the whole note), and a differential test must show it matches a full parse on a corpus and on randomized edits. Full reparse remains the reference. The buffer behind `LiveDoc` is chosen in the spike (a rope such as `ropey` or `crop`, or the plain buffer). Its line-break rules must match the terminator table (LF, CRLF, and lone CR), and it must offer cheap UTF-8 to UTF-16 conversion. A rope tuned for LF and CRLF only would mis-map lone-CR files.

### 7.3 Live mirrors and block embeds

- Any paragraph, task, or section can be embedded in any number of notes. Editing any copy updates the source `.md` file and every other open mirror. Checking off a task in a note that embeds it patches the source file and streams the change to every other open pane that shows that block.
- **Syntax.** Cross-note embeds are written `![[Note#^block-id]]`. `![[#^block-id]]` is the same-note form, as in Obsidian. Inserting an embed writes or reuses the portable anchor in the target note (D4). Headings embed as sections.
- **Binding.** Resolve a block embed by block ID through the alias chain, then render its slice against the target note's full-document session. Map child ChangeSet positions into the full document. Keep slice bounds mapped through edits elsewhere and recompute them from the live parse after edits and moves. If the target moves or disappears, resolve it again by ID. Missing or ambiguous targets are read-only and show a message; no edit is applied at stale offsets.
- **Split rejection.** Reject an edit that would split a single-block slice into several structural blocks. Explain how to open the source note or convert to the containing section embed. Splitting from the source note is allowed. The check parses the post-edit slice text with the same Comrak build compiled to WASM (default; the spike decides, D16). Running it in the webview needs `'wasm-unsafe-eval'` in the content security policy (D110). Authoritative ranges still come from the core after the live parse.
- **Mounting.** Mirrors mount an editor only while in or near the viewport and render static output otherwise (D7). The count of mirrors is not limited.
- **Static until focus (proposed, spike-validated).** Mounting a full `EditorView` for every mirror near the viewport can cause layout thrash while scrolling a dashboard. The alternative is to render every mirror as static output and mount an editor on pointer-down or focus, flushing and tearing it down on blur. Task checkboxes then dispatch the same revision-checked task patch without any editor. This depends on the static render matching Live Preview exactly, so it uses the same token set and the same decorations pipeline, and the spike (7.1) must show no visible jump or lost selection at the handoff. If it fails, keep viewport-bounded mounting.

### 7.4 Cycles

Pass a path-scoped `Set<CanonicalNoteId>` down embed rendering. On re-entry (a note or block that would recurse), show a cycle placeholder instead of mounting another editor. Sibling embeds get independent ancestor sets.

### 7.5 Live Preview decorations

- The editor does not re-render the document while typing. It keeps the incremental `@lezer/markdown` syntax tree and applies view-only `Decoration.replace` ranges that hide Markdown markers (`**`, `#`, `[[`, `]]`, and similar) on lines not touched by any selection range (D6).
- Line-level styling (heading size, list indent) applies whether or not the cursor is on the line. Only marker visibility toggles with the cursor, so line heights do not shift when the cursor enters or leaves a line.
- Decorations never change the stored document; text stays byte-for-byte as written, and copying yields raw Markdown.
- Decorations rebuild only for changed ranges in the visible viewport. During IME composition, the composing line's decorations do not change.
- Decorations that span line breaks or change vertical layout (block widgets, embeds, math, tables, folded regions) are provided by a `StateField` through `EditorView.decorations`, never a `ViewPlugin`, because the viewport depends on block heights and plugins run after it is computed. Widgets are immutable: a change creates a new `WidgetType` whose `eq()` lets the view reuse the DOM. Inline replaced markers are also listed in `EditorView.atomicRanges` so the cursor skips them. Mode toggles wait until an IME composition commits, and a cancelled composition leaves the committed text intact. Confirm each in the Stage 4 spike (D23, decorations part; 7.1 lists them).
- Block ranges stay Rust-authoritative; Lezer ranges are never used for indexing or patching.

### 7.6 External changes and undo

- A session is **clean** when it has no edits since its last successful save (pending autosave counts as dirty). Clean sessions reload after an external change. Dirty sessions keep their draft and show a conflict. Nothing is silently merged or overwritten. The app's own writes are recognized by write tokens.
- **Three-way compare.** When a dirty session conflicts with an external change, the conflict view offers a compare of the session's base revision, the draft, and the file on disk. The user picks per hunk, and nothing is applied until they confirm. It is the same surface when Yrs state conflicts with an unmarked external edit (W7).
- Inspector and task edits on an open note are session transactions and enter undo history. For values stored in the catalog, and for moves between stores, see the next bullet (D98).
- **Undo across stores (D98).** Cmd+Z undoes the last thing the person did in a note's session, whichever store it touched, and it never rewrites history: the catalog is append-only, so undoing an app value appends a new event. Until Stage 4 there are no sessions, so inspector edits are not in undo history at all (D22). This section is specified for vaults with collaboration off. With collaboration on, see W7 and D108.
  - **A step.** Each inspector, task, or transition action on an open note is one **step**. A step has a text part (a CodeMirror transaction, as now), an app part (for each changed app value: the entity, the key, the value before, the value after, and the head event IDs the action wrote), or both. Typing creates text-only steps. A transition batch (D95) is one step. The session keeps one ordered history, so undo and redo follow the order the person acted in. An implementation may keep CodeMirror's history for the text parts and a parallel list for the app parts if the order is the same.
  - **Undoing an app part.** It appends a `property.set` that restores the value before the step, or the catalog's existing clearing form when there was no value before. It is revision-checked against the head event IDs the step wrote (4.3). If another event for that key has landed since, from another device, the CLI, or a conflict resolution, the undo is refused. Nothing changes, the step is discarded from history with a notice naming the key, and the next Cmd+Z undoes the step before it, so a stale step never blocks the ones under it. Redo does the same in the other direction.
  - **All or nothing.** A step with both parts is undone whole or not at all. The app part is written when the step happened, not at save, so undoing it is a durable catalog write at once. The text part is a buffer change that the normal save writes. Undoing writes the app part first and applies the text part only if that write succeeded.
  - **Moves and promote or demote (D52, D62).** A move value, promote, or demote stays inside one note, so it is one step in that note's session. Content that moves between notes is a block move (5.7), which is not an undo step, and a block's properties travel with it: Markdown properties as text, and app values by the block's ID, which a block move keeps. A move value, promote, or demote is one step, and undoing it is the reverse move through the same journaled path: write the original location, verify, then retire the other. It is not atomic across stores. If the app closes between the two parts, the value is in both stores and is reported as the existing storage-authority conflict, which running the undo or the move again finishes. A value is never lost, and an undo that finds the destination already holding a different value is refused like any move (D52).
  - **What is not a step.** Layout changes, migrations, constructors, block moves, and extract to note are not editor undo steps. Block moves and extraction span several files and have their own journal (5.7, 5.9), and migrations have theirs (5.8).
  - **Outside events.** A catalog event for an open note's key from another device or the CLI does not clear the session's history, but it makes any step that wrote that key stale. CLI patches to the note's Markdown still clear it, as above.
  - **No session, no history.** A note with no open session has no undo history, so an inspector edit made without one cannot be undone with Cmd+Z.
- CLI patches to a clean open note are revision-checked, apply to all views without entering history, and clear that session's undo history.
- Remote Yrs updates apply with `addToHistory: false` and a remote-origin annotation that prevents echo to Yrs.

## 8. Workstreams

Each workstream has its own exit criteria. They start after the stage they depend on and can overlap.

### W1 — Workspace and interactions

- **Purpose.** Turn the window into the declared workbench: every region is a panel of a declared kind, placed in a tree of splits and tab groups that the user edits, saves, and switches. W1 also owns the interaction layer (command palette, completion popovers, previews, drag and drop, keys) and the dense, virtualized lists and tables. It adds no fixed regions, modes, or property names (D8, D25, D31).
- **In plain words.** Make the window a set of panels the user arranges and saves, and make the interactions (palette, completion, drag and drop, dense lists) work on top of that.
- **Depends on.** W2a tokens and layers for styling. Stage 2 for the property data that inspector and table panels show. Stage 3 for query, view, and diagnostics sources. Stage 4 for editor panels backed by sessions. The layout reader, command registry, palette, and virtualized lists can start before Stage 4. Panels that need a session wait for it.
- **Not in scope.** Named modes (D8). Pixel coordinates in saved layouts. Plugin-defined layout containers (W4 slots are separate). Theme resolution (W2b). Graph and whiteboard rendering (W6). Collaboration (W7).
- **Build order.** Each step is one reviewable slice with tests, and a later step may start only when the earlier one passes its checks.
  1. Layout file schema, reader, in-code fallback (editor, file tree, and `record` panel, D83), and the placeholder panel for unreadable nodes.
  2. Weight normalization and restore after resize and restart, plus the Dockview weights spike (is a wrapper needed).
  3. Pane host: one panel kind at a time (`note`, `list`, `table`, `view`, `record`, `canvas`), each a thin renderer over a source and a scope.
  4. Moving views between containers (drag a tab or view to an edge or another group, and a keyboard-reachable "Move to" menu for the same action).
  5. Docks (D86): the `docks` member, placement, sizes, folding to a strip, and moving views into a dock.
  6. Command registry, `keymap.json` overlay, chord conflict diagnostics.
  7. Command palette dialog.
  8. Layout editor (D87), after the registry and palette exist.
  9. Completion and hover popovers on anchor positioning with the feature-detected fallback.
  10. Virtualized explorer, backlink tree, and tables with the ARIA treegrid model.
  11. Dense tables and boards, then the diagnostics triage and the Problems panel.
  12. Pane collapse transitions.
  13. Constructor triggers (5.9, D75), which are editor and workspace interactions: unresolved-link clicks with the predicate schema hint (D79), the palette and `/instantiate`, and extract block to note (D80) once block moves (5.7) exist.
- **Design reference (D73).** The Workbench design shows the intended feel: an activity bar, primary and secondary sidebars, editor groups with tabs, a bottom panel, a status bar with the active layout, drop zones for splitting, a view context menu, a layout tree editor, sash resizing with snap points, folded icon strips with badges, and saved layouts. It is a reference for behavior only. Everything it shows is built from the declared layout below (panels, splits, docks), and the schema and the roadmap win where they differ.
- **Docks (D86).** A layout may declare **docks**: named containers attached to the edges of the window, such as a sidebar or a bottom panel. A dock holds a panel tree like any other area, and it can fold to a thin icon strip. They are declared in the layout file, so the app ships none and names none. Details:
  - **Shape.** A layout file may carry `docks`, a list. Each dock has `id`, `side` (`left`, `right`, `top`, or `bottom`), `size`, an optional `strip`, and `root`, any `split` or `tabs` node. A dock never holds another dock. The names a person gives docks and panels are free text, and no name has a built-in meaning.
  - **Placement.** The `root` of the layout fills the middle area. Left and right docks run the full height of the window area, and top and bottom docks take the width between them. At most one dock per side. A second dock for a side is skipped with a diagnostic.
  - **Size.** `size` is a fraction of the window width (left, right) or height (top, bottom), clamped to 0.05 through 0.5, with 0.2 when it is missing. It is never pixels. The user resizes a dock with its sash, and the new fraction is saved on the next layout write.
  - **Folding.** A dock folds to a strip one icon wide. Whether a dock is folded is device-local state. A dock with `strip: "always"` keeps the strip visible while open, and the default `"folded"` shows it only while folded. The strip shows one icon per panel (an `icon` name from the bundled set, or the first letter of the panel's name), and choosing one opens the dock on that panel. A panel may declare `badge`, `{ "view": "<saved view id>" }`, and the strip then shows that view's row count. Folding uses the pane transition rules above and an instant swap when transitions are unavailable.
  - **Moving.** A tab or view can be dropped on a dock, and the keyboard "Move to" menu (step 4) lists each dock by its name. The palette offers "Toggle dock: <name>" for every declared dock, and people bind keys to it in `keymap.json`.
  - **Failure modes.** An unknown `side`, a dock with no panels (it is hidden), a `root` that is a dock, a duplicate dock ID, and a `size` outside the range. Each is skipped or clamped with a diagnostic and the rest of the window keeps working.
  - **Dockview.** The weights spike (build order 2) also answers whether Dockview's edge groups can host docks or a thin shell around it is needed. The layout file does not change either way.
- **Layout editor (D87).** The command `layout.edit` opens an editor for the active layout. It is a dialog opened by a command, not a new panel kind or a mode, and it works the same on the in-code fallback layout (D83), where saving writes a first layout file. It is generated from the layout contract and names no panel. It has:
  - **A tree.** The layout drawn as a tree of docks, splits, tab groups, and panels. A node is selected with the keyboard or the pointer, and can be added, duplicated, deleted, moved, indented into a split or tab group, or outdented. Every pointer drag has a keyboard command.
  - **A property form.** For the selected node: its name; for a split, direction; for a child, weight; for a dock, side, size, and strip; for a panel, kind, source, scope, icon, and badge. Kind comes from the closed list in D31, and the source choices are the folders, tags, saved views, and link sets the vault declares. The form can only produce values the contract allows, and it generates unique IDs and normalized weights.
  - **A live preview.** The draft is applied to the real window on a copy. Nothing is written until Save, and Cancel or Revert restores the window. The active layout choice stays device-local, so a preview cannot change another device.
  - **A JSON view.** The same draft as text, editable. Text that is not valid JSON cannot be saved. Text that is valid JSON saves as written, and anything the app cannot read degrades to a placeholder (D81) with a diagnostic, because hand edits are allowed to be wrong.
  - **Layout files.** A list of the vault's layout files with Use on this device, Duplicate, Rename, and Delete. Deleting the active layout returns the device to the fallback layout. Delete asks first.
  - **Saving.** Save writes through the layout writer (atomic, weights normalized, unknown members kept). The editor remembers the file's content hash when it opens, and if the file changed on disk since then (a hand edit or a sync), it shows a conflict and never overwrites (invariant 7).
- **Proposed, not yet a decision (confirm before building).** Layout switch rules: an optional `when` on a layout, drawn from the same small fixed set as keymap conditions, with an "ask me" default. Until confirmed, a person switches layouts by choosing one.

- **Recursive splits.** Every Dockview leaf is a pane. Splits nest horizontally and vertically and are governed by relative weights, not pixel coordinates. Saved layouts store normalized weights and re-apply them on restore and resize. A short spike confirms Dockview can be driven by weights or needs a thin wrapper.
- **Zero-reflow transitions.** Pane collapses run as scoped view transitions: call `element.startViewTransition()` on the workspace root and set `view-transition-scope: all` on repeated component containers. This is not Baseline, so feature-detect and fall back to an instant swap. Honor reduced motion.
- **Anchor positioning.** Floating `[[` menus, slash menus, hover previews, and block toolbars use CSS anchor positioning (`position-anchor`, `position-area`, `position-try-fallbacks`) so they flip and track targets without JavaScript resize loops. The feature is Baseline since January 2026 in current browsers, but embedded webviews can lag, so feature-detect with `CSS.supports` and fall back to a helper that reads the anchor rectangle once per open. Prefer the native Popover API for top-layer and light-dismiss behavior.
- **Interactions.** Command palette in a modal `<dialog>`. `[[`, `/`, and block-ID autocomplete popovers with full keyboard navigation. Hover link previews. Drag-and-drop ghosts for blocks and tabs; dropping a block on a note triggers a block move (5.7) or an embed insertion (7.3). Completion lists come from the core and carry canonical IDs.
- **Virtualized trees and tables.** The file explorer, backlink tree, and query tables reuse TanStack Virtual: a scrollable outer element, an inner spacer sized to the total virtual height, and rows positioned with `transform: translate3d(0, y, 0)`. The DOM holds only the viewport plus overscan (about 40 rows at typical heights) regardless of total rows. This is an acceptance property, not a tuned constant (D5). Keyboard navigation and focus survive row recycling, with ARIA row semantics. Logical focus is held in state as a stable row ID and a column, not as a DOM node. When recycling or a sort removes the focused row from the DOM, focus moves to a proxy or to the row re-rendered at its new index, and the screen-reader announcement names the same item. Grids follow the ARIA treegrid keyboard model (row focus and cell focus, selection with `aria-selected`) and add no stray tab stops on sort buttons or column resizers.
- **Declared layouts and panels (D31).** `.notes-app/layouts/*.json` holds panel trees: nested `split` nodes (direction and child weights) and `tabs` nodes that hold panels. A panel names a `kind` (`note`, `record`, `list`, `table`, `canvas`, or `view`), a `source` (the focused note, a folder, a tag, a saved view, a link set), and a `scope` (follows focus, pinned, or whole vault). The explorer, backlink list, and inspector are ordinary panels of these kinds, not special cases. A device has one active layout. Which one, the open tabs, zoom, and window geometry stay local. When a device has no choice stored, or the stored file is gone, it uses the in-code fallback, except that a vault with exactly one layout file uses that one. With several layout files the app keeps the fallback and shows a non-blocking "Choose a layout" prompt, because no layout is more correct than another (D94). When no layout file exists a minimal fallback in code (editor, file tree, and a `record` panel for the inspector, D83) is used, and editing the layout writes a file. A node the app cannot read becomes a placeholder panel with a diagnostic, so one bad entry never breaks the window. There are no named modes (D8).
- **Panel kinds and view kinds (D84).** `note` (the editor) and `record` (the inspector, 5.3) are their own renderers. `list` and `table` are shorthand for an in-memory view (6.3) of the panel's `source` with default fields, drawn by the same renderer as a saved view of that kind, so "Save as view" works from them and there is one list renderer and one table renderer. A `view` panel names a saved view by ID and draws it with that view's own kind (`table`, `list`, `board`, `tree`, or `graph`). A `list` or `table` panel whose source is a saved view behaves as a `view` panel of that view. The default fields of the in-memory view are a closed rule (D96, 6.3): `name` for a list, `name` and `path` plus up to four schema properties for a table. `canvas` hosts the whiteboard and graph surfaces (W6).
- **Panel source and scope (D88, D89).** Every panel has both `source` and `scope`. Neither has a kind-specific default, so a panel missing one becomes a placeholder with a diagnostic. The values are:

| Member | Value | Meaning |
|---|---|---|
| `source` | `"focus"` | The focused note. |
| `source` | `{ "folder": "<path>" }` | Notes under a folder (`"/"` is the whole vault). |
| `source` | `{ "tag": "<tag>" }` | Notes with that tag or a nested tag. |
| `source` | `{ "view": "<saved view id>" }` | The rows of a saved view (6.3). |
| `source` | `{ "links_to": "focus" }` or `{ "links_from": "focus" }` | Notes that link to, or are linked from, the reference note. |
| `scope` | `"follows_focus"` | The reference note is whichever note has focus. |
| `scope` | `{ "pinned": "<note entity ID>" }` | The reference note is fixed. The catalog entity ID (D52) keeps it through an in-app rename. |
| `scope` | `"whole_vault"` | There is no reference note. |

  The **reference note** is the note that `"focus"` in a source, and a tree view's root, resolve against. A source that needs a reference note (`"focus"`, `links_to`, `links_from`) in a `whole_vault` panel is invalid and becomes a placeholder. A `note` or `record` panel needs `follows_focus` or `pinned`. A `list` or `table` panel with a `folder` or `tag` source works in any scope. A pinned note that no longer exists shows a placeholder that offers a relink, and nothing is guessed after an external rename (D52). Sources hold no expressions, because a saved view is how a panel gets one (D30), so there is one query language and not two.
- **Tree views (D90, D91).** A tree view follows its declared predicate and direction from the panel's reference note, so it works in `follows_focus` and `pinned` panels and is invalid in a `whole_vault` panel (placeholder with a diagnostic). A note reachable by more than one parent is drawn once, at its shallowest depth, under its first parent in a deterministic order: breadth-first, then the view's `sort`, then note path. Edges that would repeat a note, including a cycle, are not drawn. The note shows a small "also under N" marker, and its other parents are listed in the inspector and on hover, so the structure stays visible without duplicating rows.
- **Declared key bindings.** `.notes-app/keymap.json` binds key chords to command IDs from the registry that the core and plugins publish, with an optional `when` context, and overlays the defaults held in code. Its format is the keymap file contract below (D112).
- **Dense tables and boards (D43).** A table or board view supports a pinned first column, keyboard cell navigation that enters edit mode only on Enter, sticky group headers with aggregates (count, and any declared formula) computed in SQLite, and inline value renderers (progress bar, pill, badge) chosen by the view spec and visual rules, never by property name.
- **Diagnostics triage.** Diagnostics never open a modal. Info items appear only in the inspector or on hover. Warnings get a dotted underline and one indicator in the pane header. Errors get a header pill with a one-click fix when one exists. A vault-wide Problems view is an ordinary `list` panel over the diagnostics source, so it is a declared layout entry and not a special case. An import that yields thousands of diagnostics is summarized by count and kind, not drawn inline.
- **Layout file contract (D81).** A layout file is a JSON object with `format` (an integer, 1 for now), `id` (the file name without `.json`), an optional `name`, and `root`, one node. Every node has a unique `id` and a `type`. A `split` node has `direction` (`row` places children side by side, `column` stacks them) and `children`, a list of nodes. Each node inside `children` carries a `weight`. A `tabs` node has `panels`, a list of panels, and may also carry a `weight` when it is a child. A panel has `id`, `name`, `kind`, `source`, and `scope`, as in D31, and may have `icon` and `badge` (D86). The file may also have `docks`, a list of docks (D86). The active tab is device-local state, so the file has no `active` member. A node with an unknown `type` becomes a placeholder panel, and members the app does not know are kept when it rewrites the file. Weights are read as ratios and normalized, so only proportions matter. A missing, zero, negative, or non-numeric weight reports a diagnostic and takes the mean of the valid sibling weights, so it gets an average share while the valid ratios stay as written. When no sibling weight is valid, all children share equally (D93). A layout file over 1 MiB, or nested deeper than 32 levels, is not loaded: it is reported as unreadable and never truncated, and the device uses its previous or fallback layout (D92). The file has the format version and unique node IDs above. A file with a newer version than the app understands opens read-only and is not rewritten. Layout files are app-owned synced state: they are written atomically (temporary file, then rename), a hand edit reloads without a restart, and two devices changing one file produce a flagged conflict, not a merge.
- **Keymap file contract (D112).** `.notes-app/keymap.json` is a JSON array of binding objects, read in order. Each binding has `key` (a chord), `command` (a command ID from the registry, opaque to the core), and an optional `when`. A chord is zero or more of the modifiers `mod`, `shift`, and `alt`, then one key, joined by hyphens and read without regard to case, for example `Mod-Shift-p`. `mod` means Cmd on macOS and Ctrl elsewhere. A chord that contains `+` is invalid. The core normalizes a chord to lowercase with the modifiers in the fixed order `mod`, `shift`, `alt`, joined by `+` (`mod+shift+p`), and matching uses that form. `when` is one condition, or several joined by `&&`, from the closed set `editor`, `modal`, `palette`, `panel:<kind>`, and `global` (which is the same as no `when`); conditions are sorted and duplicates dropped. Two bindings with the same normalized chord and `when` produce a `keymap_chord_conflict` diagnostic, and the later one wins. An entry that is not an object, lacks a string `key` or a non-empty `command`, or has an invalid chord or condition is skipped with a diagnostic naming its array index, and the other entries still load. A file that is not a JSON array loads no bindings and reports one diagnostic. Deleting the file restores the in-code defaults. A change to this format needs a new decision and changes the contract, `spec/schemas/keymap.schema.json` (D117), the Appendix B example, the parser, and every test and fixture that writes the file, in one commit.
- **What stays local.** The active layout choice, which docks are folded, open tabs, zoom, scroll, window geometry, and per-panel column and sort changes (D100) are device-local workspace state under the per-vault store (D67). They never sync, so restoring one device cannot rearrange another.
- **Failure modes.** An unknown `kind`, a `source` that no longer exists, a saved view that was deleted, a circular source reference, an empty `tabs` node, duplicate node IDs, and a file edited while a drag is in progress. Each becomes a placeholder panel or a skipped node with a diagnostic, and the rest of the window keeps working. A drag that is cancelled changes nothing.
- **Keyboard and accessibility.** Every pointer interaction has a keyboard path: moving a view between containers, resizing a split, folding a sidebar, switching tabs, opening the palette, and choosing a completion. Focus returns to the element that opened a popover or dialog. Moves and drops are announced by name. Severity and state are never color alone. Reduced motion turns transitions into instant swaps.
- **Measurements to record.** DOM row count against total rows on a large synthetic list; time to restore a layout with many panels; palette open latency; popover placement with and without anchor positioning; startup CSS and JS sizes, with Dockview loaded as a separate workspace chunk. Record results in the W1 audit file, and mark anything unmeasured as unmeasured.
- **Tests.** Empty slots appear for required and `prompt` fields and not for fields with any effective value, tab order follows schema order, and an untouched slot leaves the file byte-identical (D78); the schema hint pre-selects one constructor schema, lists several, and falls back when none apply (D79); extraction round trip with anchored and unanchored blocks, referrer and same-note link healing, a crash at each journal step, and an open source session (D80); docks place, size, fold, and badge as declared, and a second dock on one side, an unknown side, and a nested dock are skipped with a diagnostic (D86); the layout editor edits a tree by keyboard and pointer, previews without writing, refuses non-JSON text, keeps unknown members, and shows a conflict when the file changed on disk (D87); layout round trip (read, normalize, write, read) with neutral fixtures; resize and restart restore; each failure mode above; hand-edit reload; chord conflict diagnostics; focus and ARIA behavior across row recycling and sort; popover fallback path; transitions fall back when `startViewTransition` is absent.
- **Exit:** layouts restore correctly after resize and restart, a hand-edited layout file reloads, and an unreadable node degrades to a placeholder; interactions target the intended note or block; DOM row counts stay bounded on a large synthetic list; overlays position correctly both with and without anchor-positioning support.

#### Layouts in depth

This section explains how the layout rules above fit together, from file to screen and back. It adds no rule. Each statement cites the decision it comes from, and the items under "Left open" at the end are explicitly not decisions.

**What a layout is.** A layout is a JSON file in `.notes-app/layouts/` (D31, D81). It describes the shape of the window: which regions exist, how they are split, which panels sit in them, and what each panel shows. It says nothing about what is currently open, scrolled, or selected. A layout is a plan for a window, and the window is that plan plus the device's own state. Because the file is synced app state, every device in a vault can draw the same shape, and because the state is local, no device can rearrange another (D67).

**Two layers.** Everything about the workspace belongs to exactly one of these.

| Layer | Lives in | Syncs | Holds |
|---|---|---|---|
| Layout | `.notes-app/layouts/<id>.json` | Yes, as app state (D81) | Docks and their sides, sizes, and strips; splits and directions; weights; tab groups and their panels; each panel's name, kind, source, scope, icon, and badge |
| Workspace state | Per-vault store, `workspace-state.json` (D67) | No | Which layout this device uses; which docks are folded; the active tab in each group; open notes; zoom; scroll; window geometry; per-panel column and sort changes (D100) |

A useful test: if two people share a vault and one of them changes a value, should the other see it change? A panel's source should, because it is part of what the layout means. The active tab should not, because it is only where that person happens to be.

**How local state attaches (D100).** Local state is keyed by the layout's `id` and the node's `id`. It survives a reload and a layout edit for every node whose `id` still exists, and a node that moves between groups or docks keeps its state. Panels with the same `id` in two different layouts do not share state, because each layout file is a separate plan. State for a node or layout that no longer exists is discarded. A per-panel column and sort change (6.3) is stored with a hash of the panel's `kind`, `source`, and `scope`, so it is dropped when the layout file changes what the panel shows.

**Lifecycle.** A layout goes through the same steps on every launch and every reload.

1. **Choose.** The device picks the layout to use (D94). A stored choice wins if its file exists. With no stored choice, or a stored file that is gone, the device uses the in-code fallback, except when the vault has exactly one layout file, which is used. With several files the fallback stays and a non-blocking prompt offers the choice. With no files the fallback is the only layout (D83).
2. **Read.** The reader loads the file. A file over 1 MiB or nested deeper than 32 levels is not loaded and is reported as unreadable, and the device keeps its previous layout or the fallback (D92). A file with a newer `format` than the app understands opens read-only and is never rewritten (D81).
3. **Validate.** Each node is checked on its own. A bad node is replaced by a placeholder panel or skipped, with a diagnostic, and its siblings are unaffected. Weights are normalized here (D93). Docks are checked for side, uniqueness, size range, and content (D86).
4. **Resolve.** Each panel's `source` and `scope` are resolved into a reference note and a row set (D88, D89). Panels that cannot resolve become placeholders.
5. **Render.** The tree becomes Dockview groups and the docks around them. The device's local state is applied on top: folded docks, active tabs, zoom, scroll, geometry.
6. **Edit.** The person changes the window by dragging, resizing, folding, or using the layout editor (D87). Folding and tab choice change local state only. Moving a view, resizing a split or dock, and anything in the editor change the layout.
7. **Write.** A change to the layout goes through the layout writer: atomic, weights normalized, unknown members kept (D81, D87). A write over a file that changed on disk since it was read is a conflict that the person resolves, not a merge.
8. **Reload.** A hand edit or a sync that changes the file reloads it through steps 2 to 5 without a restart (D81).

Node `id` values are the stable handle for a node, and `name` is only a label. How local state such as the active tab attaches to a node is described under "How local state attaches" above (D100).

**Geometry.** The window is built from the layout in a fixed order. The docks claim their edges first: left and right docks run the full height of the window area, and top and bottom docks take the width between them, at most one dock per side (D86). Each dock's `size` is a fraction of the window's width or height, clamped to 0.05 through 0.5. What is left in the middle belongs to `root`. Inside `root`, a `split` divides its space among its `children` in proportion to their weights, along `direction`. A `tabs` node fills the space it is given and shows one of its panels. A dock's own `root` follows the same rules inside the dock. Nothing in the file is a pixel value, so the same file draws sensibly on a small laptop and a large monitor, and a resize keeps the proportions (D93).

**What a panel shows.** A panel is a renderer plus two answers: what rows to draw (`source`) and relative to which note (`scope`). The renderer comes from `kind` (D84).

| Kind | Renderer | What `source` supplies |
|---|---|---|
| `note` | The editor for one note | The note, which is the reference note itself |
| `record` | The inspector (5.3) | The note whose properties are shown |
| `list`, `table` | The shared list or table renderer over an in-memory view (6.3) | The rows |
| `view` | A saved view, drawn with its own kind (list, table, board, tree, graph) | The view ID |
| `canvas` | Whiteboard and graph surfaces (W6) | The surface's input |

The **reference note** is resolved from `scope` (D89). `follows_focus` uses whichever note has focus, `pinned` uses one fixed note by its catalog entity ID (D52), and `whole_vault` has none. A source that needs a reference note (`"focus"`, `links_to`, `links_from`) in a `whole_vault` panel is invalid, and so is a tree view there (D90). `note` and `record` panels need `follows_focus` or `pinned`.

The consequence is that there is no special explorer, backlink list, or inspector. The explorer is a `list` over a folder in `whole_vault` scope. A backlink list is a `list` over `links_to` in `follows_focus` scope. The inspector is a `record` over the focused note. A "pinned" copy of any of them is the same panel with `pinned` scope. A person who wants a second inspector, a table of one tag beside the editor, or a pinned note beside another note declares that panel. No code changes.

**A worked example.** `workbench.json` (Appendix B) read in full, as the app does it:

| Part | What it makes | State that is not in the file |
|---|---|---|
| `dock-left`, `size: 0.2`, `strip: "always"` | A sidebar on the left holding a tab group with two panels, with its strip always visible | Whether it is folded right now; which of its two tabs is active |
| `notes`, `list`, `{folder: "/"}`, `whole_vault` | An explorer: every note under the vault root, independent of focus | Scroll position and expanded rows |
| `links-in`, `list`, `{links_to: "focus"}`, `follows_focus` | The notes that link to whichever note is focused, which changes as focus moves | Scroll position |
| `dock-right`, `size: 0.22` | A sidebar on the right with a single panel | Fold state |
| `props`, `record`, `"focus"`, `follows_focus` | The inspector for the focused note | Scroll position |
| `dock-bottom`, `size: 0.25` | A bottom panel holding `problems`, a saved view of diagnostics, with a badge fed by the same view | Fold state |
| `root`, a `tabs` node with `editor` | The middle area, one editor tab group | Open notes and which one is active |

Reading it as a person would: three docks around one editor, a vault explorer and backlinks on the left, the inspector on the right, and a problems list below. `main.json` draws the same panels without docks, as three tab groups in a row with weights 2, 6, and 2, so the two files are two arrangements of the same panels. Switching between them changes where the panels are, and what each panel shows does not change.

**Changing a layout from the window.** Every pointer action has a keyboard path (W1 keyboard section), and each does one of two things.

| Action | Changes | Written to the file |
|---|---|---|
| Drag a tab or view to another group, an edge, or a dock; or "Move to" from the menu | The tree: the panel's parent changes, and a new split or group may be created | Yes |
| Resize a sash between two splits, or a dock's edge | Sibling weights, or the dock's `size` | Yes (weights are normalized on write) |
| Fold or unfold a dock; choose a tab; scroll; zoom; move the window | Workspace state | No |
| Add, delete, duplicate, or reorder a node; edit a node's `kind`, `source`, `scope`, `name`, `icon`, or `badge` | The tree or a panel | Yes, through the layout editor and Save |
| Use another layout on this device | Which layout this device reads | No (device-local choice) |
| Duplicate, rename, or delete a layout file | The vault's set of layouts | Yes, and deleting the active layout returns this device to the fallback |

A cancelled drag changes nothing (W1 failure modes). A `tabs` node left with no panels is not shown, as in the table below.

**Editing in the layout editor.** The editor works on a copy of the active layout (D87). The tree view and the property form edit that copy and the live preview applies it to the real window, so the person sees the result before anything is written. The JSON view is the same copy as text. Save writes the file. Cancel or Revert restores the window. Two people editing one file in two places is the case the content-hash check handles: Save notices that the file changed since the editor opened and shows a conflict.

**Switching layouts.** A device has one active layout at a time, chosen by the person, for example with Use on this device in the layout editor (D87) or from the active layout shown in the status bar (D73). Nothing changes layout on its own, because there are no named modes (D8) and switch rules are still only a proposal. The choice is local, so two laptops on one vault can use different layouts while sharing the same files (D94).

**What a layout does not do.**
- It does not define what a property, type, predicate, or view means. Those are declared elsewhere, and a layout only places panels that show them.
- It does not hold open notes, history, or selection. Those belong to the device.
- It does not hold pixel sizes, colors, or fonts. Sizes are fractions, and appearance comes from themes (W2b).
- It does not run code. A layout is data, and plugins add panel contents and commands through the plugin API (W4), not by editing the layout schema.
- It does not enforce itself. A hand-edited file is allowed to be wrong, and the app degrades the part that is wrong and tells the person (D81).

**How it degrades.** One broken part never takes the window down. This table gathers the cases the rules above describe.

| What is wrong | What the person sees | What is kept |
|---|---|---|
| File over 1 MiB or deeper than 32 levels (D92) | A diagnostic naming the file; the previous or fallback layout is used | The file is untouched |
| File is not valid JSON | The same: reported as unreadable | The file is untouched |
| Newer `format` than the app knows | The layout opens read-only with a notice | The file is never rewritten |
| Unknown node `type` or panel `kind` | A placeholder panel in that position with a diagnostic | The node's members are kept on rewrite |
| Panel missing `source` or `scope`, or an invalid pair (D88, D89) | A placeholder panel with a diagnostic | The panel's other members |
| Source no longer exists (deleted folder, saved view, pinned note) | A placeholder panel; a pinned note offers a relink | The panel's declaration |
| Duplicate node or dock ID | The duplicate is skipped with a diagnostic (D86, W1 failure modes) | The other node |
| Empty `tabs` node, or a dock with no panels | The group is not shown, and an empty dock is hidden | The declaration |
| Missing or invalid weight | The mean of the valid sibling weights, or equal shares if none are valid (D93) | Valid weights as written |
| `size` outside 0.05 to 0.5 | Clamped | The value as written until the next layout write |
| Two devices changed one file | A flagged conflict; nothing merged | Both versions |

**Behaviours to cover in tests.** The existing layout lines are in the Layouts and panels group of Section 10. The behaviours this section depends on are: round trip of a layout through read, render, edit, and write leaves unknown members and node order intact; a layout restores to the same proportions after resize and restart; local state is keyed by node ID and survives a reload; a broken node yields exactly one placeholder and an unchanged neighbor; `main.json` and `workbench.json` both load and draw the panels listed above; and a hand edit reloads without a restart.

**Settled (D105, D106).** The focused note is the one the most recently focused `note` panel shows, and focus in any other panel kind or a dock does not change it. With several editor groups the most recently focused one supplies it. A drag or resize in a layout is written after about half a second with no further change, and once more when the window closes.

**Left open (not decisions).**
- Layout switch rules (`when`), the proposal already listed above. Nothing built depends on it.

### W2 — Themes, tokens, and native shell

- **Purpose.** Make every visual decision data: a layered cascade, semantic tokens, themes as token files, per-pane and per-folder scopes, and a native shell that follows the operating system. The user changes the look by editing tokens, and no component hardcodes a color, density, or font.
- **In plain words.** Make every color, size, and font a token in a file, so the user changes the look by editing tokens, never code.
- **Depends on.** W2a is small and early, and lands before Stage 3 UI work. W2b needs W1 panes to exist, because scopes attach to pane roots. The platform spike runs before any native shell promise is made.
- **Not in scope.** Semantic rules that style by data (W3). Plugin-supplied themes beyond reading a token file. A visual theme as a product default beyond the minimal fallback tokens in code.
- **Build order.** (1) `@layer` declaration and semantic tokens (W2a). (2) Density and theme switching by one attribute on `:root`. (3) Token file loader with validation and contrast checking. (4) Palette synthesis from seed colors. (5) Pane roots, scope generation, and the transclusion boundary. (6) The no-`@scope` fallback compiler. (7) Theme bindings with declared selectors (D113). (8) Theme studio. (9) Native shell adapters (accent, titlebar, Snap Layouts) behind the platform trait. (10) Material translucency with opaque fallbacks.

**W2a — Tokens and layers (early and small; lands before Stage 3 UI work)**

- Declare the cascade once, first: `@layer reset, tokens, shell, editor, plugin, user-override;`. User customizations then override core components predictably without `!important`.
- Semantic tokens live at `:root`: `--surface-base`, `--surface-elevated`, `--surface-overlay`, `--border-subtle`, `--text-primary`, `--text-secondary`, `--accent`, `--accent-contrast`, `--focus-ring`, `--density-scale`. A theme switch or density change swaps one class or attribute on `:root` and cascades without per-element JavaScript style writes.
- CodeMirror injects its built-in styles unlayered, so they beat layered rules. Style the editor through custom properties consumed by a CodeMirror theme extension and through our own class names, not by selectors on CodeMirror's built-in classes (D23). The Stage 4 spike does not confirm this; the editor styling probe below does (D102).
- **Editor styling probe (D102).** A small page with a real CodeMirror `EditorView`, the app's `@layer` declaration, and the semantic tokens above, built in W2a before any editor panel is styled. It records a result for each criterion below in `docs/spikes/editor-styling.md`, a table of criterion by webview, each cell `not run`, `pass`, or `fail` with a one-line note. A webview that was not tried stays `not run`. The criteria:
  1. **Layer precedence.** A rule in `@layer editor` and a rule in `@layer user-override`, each aimed at a property that CodeMirror's own stylesheet also sets on a built-in class, both lose to CodeMirror's unlayered rule. The same two rules aimed at the app's own editor classes win in layer order, with the later layer winning and no `!important`. The result for the built-in class is recorded as found, whichever way it falls.
  2. **Reach of custom properties.** A CodeMirror theme extension that reads the semantic tokens (`var(--surface-base)` and the rest) controls each editor part the app styles: background and text color, font family, size and line height, gutters, cursor, selection, active line, and any tooltip or completion popup the app uses. A part the extension cannot control is listed with the class-name route that does.
  3. **Switching without writes.** Changing the theme or density attribute on `:root` restyles the editor with no `EditorView` reconfiguration, no inline `style` writes (a mutation observer sees none), and no per-element JavaScript. The number of style recalculations for the switch is recorded for a 100-line and a 10,000-line document.
  4. **Our classes on decorations.** A line decoration and a mark decoration that carry an app class are styled by `@layer editor`. A property that CodeMirror also sets on the element it wraps is listed, with the route that works (theme extension or a more specific app class).
  5. **Scope.** Tokens set on one `.pane-root` reach the editor inside it. The nested-transclusion case, where the inner editor takes its own pane root's tokens and not the host's (D17), is a W2b test (below) because pane roots do not exist yet.
  - **If a criterion fails.** The failure is reported with its result, and D23 is reopened. The approach is not changed silently. Stage 3 UI work does not start until the probe has a result for every criterion in at least one target webview.

- **Exit (W2a):** the cascade is declared once and first; theme and density switch by one attribute on `:root`; `docs/spikes/editor-styling.md` has a result for each probe criterion, and none in the webviews tried is `fail`.

**W2b — Themes, scopes, and native shell**

- **Token files.** Themes are DTCG JSON (Design Tokens format 2025.10, stable since October 2025) with colors in the `oklch` color space. Light and dark variants use paired token sets or the DTCG resolver module. Palette synthesis generates ramps from a few seed colors in OKLCH, so authors do not hand-write hundreds of hex values. At load, text/surface pairs below WCAG AA contrast (4.5:1 for body text) are auto-adjusted in lightness or rejected with a diagnostic (D24). Variable-font controls expose weight, width, and optical-size axes.
- **Per-pane and per-folder scopes.** Each Dockview leaf renders a `.pane-root` with `data-theme`. Generated rules look like `@scope (.pane-root[data-theme="theme-a"]) to (.nested-transclusion) { … }`, so two panes in one window can use different themes. Which notes get which theme is declared in `.notes-app/themes/bindings.json` (D113): an ordered list of bindings, each a selector in the schema `match` form (D59: `property`, `tag`, `folder`, or `all`) and a theme ID, plus an optional `default`. The person chooses any property key in a selector, so the app recognizes no `theme` property (D25).
- **Focus emphasis.** An optional token pair dims inactive panes' chrome slightly (contrast of headers, not of note text) so the active cursor stands out. It is a token, off or on per layout, and respects reduced-motion and contrast settings.
- **Stopping at transclusions.** Custom properties inherit across an `@scope` boundary, so scoping selectors is not enough: every `.pane-root`, including nested transclusion roots, redeclares the full token set from its own resolved theme. A nested embed uses the target note's theme, never the host pane's (D17).
- **No-`@scope` fallback.** For engines without `@scope` (some WebKitGTK builds), compile rules to explicit per-pane `[data-scope-id="…"]` selectors on semantic components. Each nested embed gets its own scope ID. Themes never depend on unrestricted descendant selectors.
- **Theme studio.** Live token editing, an OKLCH picker, a contrast report, variable-font sliders, and scope preview. Scoped user overrides are saved into the `user-override` layer.
- **Selective material translucency.** Use Tauri's window APIs for macOS vibrancy (NSVisualEffectView) and Windows 11 Mica or Acrylic on the outer window. Pair them with semi-transparent OKLCH tokens, for example `oklch(0.18 0.01 255 / 75%)`, for navigation sidebars and titlebars. By default the active editor surface stays opaque for text sharpness, and translucency is not used behind inspectors, tables, or other text-dense panels. These are defaults in the token files, not fixed rules: a theme may make any surface translucent, and contrast validation (D24) still applies to text drawn on it (D115). If an effect is unsupported, disabled, or the OS requests reduced transparency, fall back to opaque tokens. Tauri documents poor resize and drag performance with Mica, Acrylic, and blur on Windows 10 1903+ and Windows 11, so on Windows the effect is off by default and enabled by a setting that says why (D48). macOS vibrancy is on by default.
- **OS accent and window-control syncing.** Query the live OS accent color and native titlebar button order and side. Support Windows 11 Snap Layouts on a custom maximize button and Linux GTK/KDE button layouts. React live to OS appearance changes (light/dark, accent, contrast, reduced transparency). Platform adapters in Rust sit behind one trait and report capabilities; the UI reads them as tokens and attributes. A platform spike confirms the concrete APIs on each OS before work starts. A custom frameless titlebar needs the window-drag and maximize capability permissions granted, and a drag region does not apply to its child buttons. Native Snap Layouts are lost on a frameless window and need custom Win32 handling, which the spike proves before it is promised.
- **Failure modes (W2b).** A theme file that does not parse, a token that references a missing token, a circular reference, an unknown color space, a contrast pair that cannot be repaired, a binding selector that matches nothing, a binding shadowed by an earlier one, and an OS capability that is missing at runtime. Each reports a diagnostic and falls back to the default tokens for that scope. One bad theme never leaves unstyled text.
- **Resolution and precedence (D113).** Bindings are tried in file order and the first match wins, then the file's `default`, then the fallback tokens in code. When a later binding also matches a note, an info diagnostic names it, so a shadowed binding is visible.
- **Measurements to record.** Time to apply a theme or density switch on a large window; style recalculation count for a switch (it should not scale with the number of rows); per-pane scope generation cost with many panes; native shell behavior on each supported OS. Unmeasured items stay marked unmeasured.
- **Tests.** Cascade order with a user override and no `!important`; each token resolves in light and dark; contrast adjustment and rejection; scope isolation including a nested transclusion with a different theme, where the editor inside it takes its own pane root's tokens (D17, D23); the fallback compiler's output equals the `@scope` result for a fixed fixture; reduced-transparency and reduced-motion handling.
- **Exit:** nested panes are styled correctly with and without native `@scope`; theme and density switches need no per-element JavaScript; material fallbacks stay opaque and readable; contrast validation is enforced; OS adaptation is verified on each supported OS.

### W3 — Semantic styling and view morphing

- **Purpose.** Let data drive appearance: rules turn indexed properties, tags, and link metrics into vetted `data-*` attributes, and declared morph bindings (D114) change how a heading's child list renders, with the Markdown unchanged either way. The app ships no rules, no attribute names, and no morph names beyond the small set a person can declare.
- **In plain words.** Let rules turn property values into styling hooks, and let declared morph rules change how a heading's children are drawn, without changing the Markdown.
- **Depends on.** Stage 3 for the expression grammar and live-query deltas. W1 for panels that draw blocks and cards. W2 for the `user-override` layer that maps attributes to visuals. Stage 4 mirrors (7.3) for morph views. Canvas styling waits for W6.
- **Not in scope.** SQL in rules. Values taken from note text. Rule actions that write to a note. Anything that changes the Markdown.
- **Build order.** (1) Rule file loader, validation, and filename ordering. (2) Evaluation against indexed values, with live-query deltas and the local-midnight refresh for `today()`. (3) Attribute injection in rendered blocks and cards. (4) The shared attribute-to-style table for canvas (with W6). (5) Morph bindings (D114) and the first morph kind. (6) Morph editing through the shared session. (7) Show-source toggle and the unknown-value fallback.

- **Rules engine.** Declarative rules live in `.notes-app/rules/*.toml` (Appendix B), loaded in filename order. Conditions use the Stage 3 expression grammar over indexed properties, tags, and link metrics, for example `property("due") < today()` or `in_degree > 15`. Never SQL.
- **Conditional attributes.** A matching rule injects vetted `data-*` attributes (`data-level="high"`, `data-stale="true"`) onto rendered blocks, board cards, and PixiJS graph nodes. Attribute names must be declared in the rule file and start with `data-`. Values are literals from the rule and are never interpolated from note text. CSS in the `user-override` layer, or the canvas style table, maps attributes to visuals. Updates arrive through live-query row deltas. Rules that use `today()` refresh at local midnight.
- **Structural block morphing (D114).** A `[[morph]]` entry in `.notes-app/rules/*.toml` changes how the child list items of a matching heading render, without changing the Markdown. It has an `id`, a `when` expression over the heading block's effective properties (the Stage 3 grammar, so the person chooses the property key and value), and a `morph` naming one of the morph kinds the app provides: `columns`, `timeline`, or `callout-grid`. The app reads no property by a fixed name. Two morph entries that match one heading resolve by file order, with an info diagnostic. Approach (D9): the morph renders the child list as a block widget made of editable slice views of the same note's session (reusing 7.3), so text cannot diverge from the source. Moving the cursor into the region, or toggling "show source", reveals the plain list. An unknown morph kind is reported once on the rule file, and matching headings render as a plain list.
- **Failure modes.** A rule file that does not parse, an unknown property, a type mismatch in a condition, an attribute name that is not declared or does not start with `data-`, two rules writing different values to one attribute, a formula cycle, and a morph entry that names an unknown morph kind. A rule file error is reported once on the rule file, and each affected note gets a single warning, never one per evaluation (as D64 does for derivation rules). Conflicting attribute values resolve by file order, with a diagnostic.
- **Safety.** Attribute values are literals from the rule and are escaped. They are never built from note text, so a note cannot inject an attribute or a style.
- **Measurements to record.** Rule evaluation time for a full vault and for one changed note; attribute update latency from a property edit to the DOM; morph render time for a large child list; memory for many mounted morph views.
- **Tests.** Same data produces the same attributes in DOM and canvas; rule ordering; the midnight refresh; morph text equals source text after edits and after an external change; the Markdown file is byte-identical before and after toggling a morph; an unknown morph kind degrades to a plain list with one diagnostic on the rule file.
- **Exit:** the same data yields the same attributes in DOM and canvas; morph views edit through the shared session and survive external changes; the underlying Markdown is unchanged in every case.

### W4 — Extension runtime and declarative slots

- **Purpose.** Let people extend the app without giving extensions the app's power. Extensions run in a sandbox, ask for capabilities that the user approves, and draw only through host-owned slots. A failed or hostile extension must never take down the window, the index, or the vault.
- **In plain words.** Let people add features safely: extensions run in a sandbox, ask for permission, and draw only in places the app provides.
- **Depends on.** Stage 3 typed queries and events for the Host APIs. W1 slots and modal layer for UI. The runtime and its limits ship before any extension UI, and the limits tests ship with the runtime.
- **Not in scope.** Raw filesystem, SQL, DOM, or JavaScript heap access for plugins. A marketplace or hosted distribution. Network access, unless a later decision adds it as a capability.
- **Build order.** (1) Manifest schema and validation. (2) Capability model, default-deny, with the approval prompt and stored grants. (3) Engine, module cache, per-plugin store, and the limits (D49). (4) Host API surface, one capability at a time, each with a timeout. (5) Typed message channel to slots. (6) Slot host and the vetted primitive set. (7) Lifecycle: install, enable, disable, remove, with grants revoked on removal. (8) Misbehavior tests for each limit.

- **Runtime first.** The Wasmtime runtime ships before any extension UI. Capabilities are declared in a manifest, approved by the user, and default-deny. Resource limits cover memory, CPU time, and host-call rate (D49). Plugins have no raw filesystem, SQL, DOM, or shared JavaScript heap. They reach notes, search, typed properties, and typed events only through capability-granted Host APIs.
- **Declarative slots.** The host provides dedicated containers in the left and right sidebars, the bottom status bar, and the modal layer (also used by core features for custom modals). Plugins send typed messages; the host renders only vetted SolidJS primitives: inputs, trees, buttons, and charts. Slots have host-owned size limits, so plugins cannot leak DOM nodes or break layout responsiveness.
- **Limits in practice (D49).** One shared `Engine`. Compiled modules are cached (serialized) and the pooling allocator is used where cold start matters. A `Store` is per plugin and disposable, because dead instances are never collected inside one. CPU limits use epoch interruption by default, which costs less than fuel. Fuel is used only where deterministic replay is required. Epochs are checked at instruction boundaries, so a bulk-memory copy across a huge memory could delay preemption: a resource limiter caps linear memory, tables, and instances to small defaults, and 64-bit memories are not enabled for plugins. Epochs and fuel do not interrupt a blocked host call, so every host function is async or wrapped in a timeout. Host functions copy validated `(ptr, len)` ranges out of guest memory and never hold slices across calls. The guest stack limit is set well below the host's async stack size.
- **Failure modes.** A manifest that is invalid or asks for an unknown capability; a denied or revoked capability at call time; a plugin that traps, spins, allocates without bound, copies a huge memory range, or blocks in a host call; a plugin that sends a malformed or oversized message; and a plugin that is removed while it owns a slot. Each fails closed, is reported against the plugin, and leaves other plugins and the host running.
- **Approvals.** A capability prompt names the plugin, the capability, and what it can reach in plain words. Grants are stored per plugin, listed in one place, and revocable. Changing a manifest to ask for more capabilities requires a new approval. Approvals never travel with a synced vault, so another device asks again.
- **Measurements to record.** Cold start with and without the module cache; memory per plugin; time to terminate a runaway plugin of each kind; host-call overhead. Record numbers and the machine in the W4 audit.
- **Tests.** One test per limit and per capability denial; a plugin that tries each forbidden access; a slot that cannot exceed its size limit; grant storage and revocation; removal while active.
- **Exit:** denied access fails closed; plugin UI cannot break host layout; runaway plugins are terminated by resource limits, including a plugin that spins, one that allocates, one that copies large memory, and one blocked in a host call.

### W5 — CLI and headless tools

- **Purpose.** Make everything scriptable without creating a second writer. The CLI queries and edits through the same Host APIs as the app, never touches SQLite or the Markdown by its own rules, and gives other tools (including local AI tools) bounded, deterministic output.
- **In plain words.** A command-line tool that does the same things as the app through the same Host APIs, never a second writer.
- **Depends on.** Stage 3 for typed queries, Stage 2 for revision-checked patching, Stage 1 for the shared index and locks, and 5.8 for migrations, which are built here (D75).
- **Not in scope.** SQL. A network server. Write tools in the MCP server. Starting a second watcher from a one-shot command.
- **Build order.** (1) Read-only typed queries over the read-only index connection. (2) Local IPC with typed Host messages and the app-running delegation path. (3) The app-closed path with the per-vault exclusive lock. (4) Safe single-note edits. (5) Bulk edits that are atomic per note. (6) `notes migrate` plan and apply. (7) Context slices. (8) The optional MCP server, off by default.

- Extend the existing read-only CLI with typed metadata queries and safe edits through the same Host APIs. No SQL.
- Use local, OS-user-scoped IPC with typed Host messages.
- **App running.** The CLI delegates to the app. If the target note is dirty, reject with `session_dirty` and change nothing. For a clean open note, serialize after pending saves, apply a revision-checked non-history patch to all views, and clear that session's undo history.
- **App closed.** Mutations take an exclusive per-vault OS lock and use the shared per-user index. If IPC is unavailable but the lock is held, return `index_busy`. Read-only queries use read-only SQLite connections and a shared lock, so parallel scripts do not block each other. One-shot commands never start another watcher.
- Bulk mutations are atomic per note: a dirty or stale note is skipped and reported, and the command exits non-zero.
- **Migrations.** `notes migrate <id> --plan` prints the dry-run plan and `--apply` executes it under the app's rules (5.8).
- **Context slices (D38).** `.notes-app/contexts/*.json` declares the start note (passed as an argument), allowed hops (predicate, direction, depth), what to include (fields and block kinds), a hard `max_chars`, and an output format (`json` or `markdown`). `notes context <id> <note>` compiles a deterministic packet: stable ordering, nearest first, cut at the limit with a marker naming what was left out. It reads through the read-only index connection, so the desktop app can be closed. The budget is in characters, not model tokens, because tokenizers differ.
- **Optional MCP server.** The same packets and read-only typed queries may be exposed to local AI tools through an MCP server. It is off by default, runs over stdio or a local socket and never a network port, has no write tools, and needs the user to enable it.
- **Output and exit codes.** Every command offers a stable machine-readable format with a documented schema and a human-readable one. Exit codes distinguish success, partial success (some notes skipped), usage error, `session_dirty`, `index_busy`, and failure. Ordering in output is deterministic. Nothing prints secrets or absolute paths outside the vault unless asked.
- **Safety.** A command that would write shows what it will change with a dry-run option, and a bulk command lists every skipped note and the reason. The CLI never edits a note whose revision changed after it was read. It never bypasses the app's rules for a dirty note.
- **Failure modes.** App running but IPC unreachable; lock held by another process; index missing or older than the floor (D45); stale revision on write; invalid plan file; a context slice whose start note does not exist; an MCP client that asks for a disabled tool. Each reports a precise, actionable message.
- **Measurements to record.** Query latency on a large index with the app open and closed; lock contention with parallel read-only scripts; context slice generation time and size against `max_chars`.
- **Tests.** App-running delegation, dirty rejection, and clean-note patching; app-closed locking with a simulated competing writer; parallel read-only queries; migration plan equals apply for the same input; context slice determinism and truncation marker; MCP off by default, stdio only, no write tools.
- **Exit:** the app and CLI cannot create competing writers or duplicate indexing.

### W6 — Canvas, graph, and whiteboard

- **Purpose.** Show relationships and spatial thinking without changing the model. The graph and whiteboard are views over the same notes, predicates, and blocks, and anything selected or edited there resolves to the same canonical IDs as the editor.
- **In plain words.** Draw notes and their links as a graph or a whiteboard, as another view of the same data.
- **Depends on.** Stage 3 relations and predicate declarations. Stage 4 sessions for the floating editor. W1 for panel hosting. W3 for the attribute-to-style table. The renderer spike runs before the renderer is chosen.
- **Not in scope.** Whole-vault graphs by default. Layouts that the app computes with hardcoded predicate meanings. A separate data model for the whiteboard that bypasses notes.
- **Build order.** (1) Renderer spike on plain PixiJS objects with culling and level of detail. (2) Local neighborhood graph with predicate toggles. (3) Selection and navigation to canonical notes and blocks. (4) Level-of-detail thresholds as tokens. (5) W3 attribute styling on nodes. (6) The floating editor on a session. (7) The whiteboard canvas and its storage format. (8) WebGPU with the WebGL fallback.

- PixiJS panes for the graph and whiteboard, each with one canvas and one floating CodeMirror 6 editor that uses the same extensions and session model as note panes. WebGPU when available, WebGL fallback. Canvas coordinates may use binary IPC; ordinary UI data stays typed. W3 rules bind to canvas styles through the same attribute-to-style table.
- **Graph at scale (D43).** A graph panel opens on the local neighborhood of the focused note (1 or 2 hops, by the same hop rules as context slices), never the whole vault. Which predicates are drawn, and how each is encoded (line style, direction, layout role), come from the predicate declarations and the panel's view spec, with a per-panel toggle. Level of detail follows zoom: labels only on hub nodes when zoomed out, titles at medium zoom, cards, badges, and predicate labels when zoomed in. Thresholds are tokens, and the app names no predicate.
- **Renderer choice.** Start with ordinary PixiJS display objects, culling, and the level-of-detail rules above. `ParticleContainer` is documented as stable but experimental and carries limits: an explicit `boundsArea`, one shared texture atlas, no children, filters, masks, or pointer events, and so external spatial hit-testing. Use it only if a spike shows plain objects miss the frame budget at the target node count. No public benchmark covers instanced edges or label level of detail, so the spike measures them.
- **Accessibility and alternatives.** A canvas is not readable by assistive technology, so each graph and whiteboard has a list or tree view of the same nodes and edges, reachable by keyboard, with the same selection and navigation. Colors never carry meaning alone, and level-of-detail changes are announced when they change what is readable.
- **Failure modes.** No WebGPU or WebGL; a focused note with no neighbors; a predicate with a very high degree; a node whose note was deleted or is unavailable (not downloaded); a cycle; and a floating editor whose block was moved. Each degrades to a message or a reduced view, never a blank pane.
- **Measurements to record.** Frame time at several node counts with plain objects; the same with `ParticleContainer` only if plain objects miss the budget; label level-of-detail cost; memory for large neighborhoods. No public benchmark covers instanced edges or label level of detail, so the spike produces these numbers.
- **Tests.** Selection resolves to the same note and block IDs as the editor; hop expansion follows the same rules as context slices; level-of-detail thresholds switch at the configured zoom; the fallback renderer produces the same graph; the list view matches the canvas contents.
- **Exit:** graph selection and navigation resolve to the same canonical notes and blocks as the editor; the fallback renders correctly; the floating editor edits through sessions.

### W7 — Yrs collaboration and optional peer-to-peer

- **Purpose.** Allow several devices or people to edit the same notes offline and converge, without a hosted service and without making Markdown less portable. Collaboration is opt-in per vault. When it is off, nothing in this workstream is active.
- **In plain words.** Let several devices edit the same notes offline and converge, only when the user turns it on.
- **Depends on.** Stage 4 sessions and external-change handling, Stage 1 catalog events and checkpoints, and the three-way compare (7.6). The W7 spike runs before the design is committed.
- **Not in scope.** A hosted sync service. Real-time presence over a network by default. Collaboration state inside Markdown (D41). Changing how a vault behaves when collaboration is off.
- **Build order.** (1) The spike on recorded edit traces: tombstone growth, state vectors, diff sizes, garbage collection with an undo manager, block anchor options, and, for each provider in the sync ledger, the delay between a device's last local observation and the last delivery of a sync file (D109). (2) Append-only Yrs update logs under `.notes-app/yrs/`. (3) Applying remote updates to sessions with `addToHistory: false`. This step waits for D108. (4) Materialization with markers and quiescence. (5) Checkpoints and acknowledged pruning. (6) Block identity across remote updates. (7) Unmarked external edits through three-way compare and explicit import. (8) The optional direct peer mode.

- Without collaboration, Markdown is the source of truth. Collaboration uses append-only Yrs update logs in `.notes-app/yrs/` that travel through the user's existing file-sync provider. No hosted sync service by default; direct peer collaboration is opt-in.
- When collaboration is enabled, Yrs state is authoritative and Markdown is its deterministic projection. In that mode property patches, inspector edits, task toggles, and CLI edits become Yrs transactions instead of Markdown byte patches, and revision checks apply to Yrs state.
- **Materialization.** Any device may materialize after its local Yrs state and observed incoming sync files have been quiet for five seconds (a starting value that has not been measured, D109); this is local observed quiescence, not a global lock, and it is not what protects a file: the marker hash check below is. Before writing, write a content-hash-addressed marker holding the Yrs state vector and the Markdown hash. Identical hashes are no-ops. Materialization overwrites a Markdown file only when its current hash matches a known marker. After writing the marker and before replacing the file, the device checks again and abandons the write if a new Yrs update or incoming sync file has appeared (D109). Marked stale projections and provider conflict copies are not external edits: wait for Yrs updates and regenerate from the merged state. A file matching no marker is an unmarked external edit; it is preserved and needs an explicit import into Yrs.
- Yrs logs checkpoint on the same pattern as the catalog: a merged-state checkpoint, pruned only after every active device acknowledges it.
- **No marker in the note (D41).** Collaboration state is recorded in `.notes-app/yrs/` and the materialization markers, never as a frontmatter key or footer in the Markdown, so a note stays portable and an external tool sees only ordinary text. An unmarked external edit while Yrs is authoritative is preserved and shown through the three-way compare (7.6) with an explicit import.
- **Open question: block anchors.** Whether a block's identity inside a shared Yrs document should be held as a Yrs relative position instead of being reconciled by fingerprint after merges is undecided. Concurrent edits to one block by two peers can move its fingerprint away from its catalog ID. Yrs provides persistent relative positions (`StickyIndex`) for this, so the option is real. Yrs tombstone growth, state-vector and diff sizes, and garbage-collection behavior with an `UndoManager` after long offline edits are also unmeasured, so the W7 spike tests all of it on recorded edit traces and records the result.
- Block identity across remote updates: the receiving device reconciles by fingerprint using the external-edit rules; the author's `identity.transition` events arrive through the catalog.
- Remote updates apply to CodeMirror with `addToHistory: false` and a remote-origin annotation.
- **Undo in collaboration mode (open, D108).** D98 was specified for vaults where Markdown holds the text. With collaboration on, Yrs holds the text, so a step's text part is a Yrs transaction, and how a step with both a text part and an app part undoes is not decided. Questions: what one step is in the Yrs update log; what happens when a remote edit has touched the range the step changed; and whether the app part's stale check (D98) changes. Proposal, to be tested in the W7 spike and not built until confirmed: the text part undoes through a Yrs undo manager that tracks only local changes; the app part follows D98 unchanged, written first; and the whole step is refused, like a stale step, if a remote edit has touched the text range the step changed, so a step is still all or nothing.
- **Failure modes.** A log file that is truncated or partly synced; a marker that does not match any Markdown hash; a provider conflict copy of a log or a projection; a device that never acknowledges a checkpoint; a peer that sends an update for a note that does not exist or is unavailable; and a very large offline backlog. Each is reported, never silently resolved, and no Markdown file is overwritten without a matching marker.
- **Turning it on and off.** Enabling collaboration for a vault is an explicit action that explains what changes (Yrs becomes authoritative, edits become transactions). Turning it off materializes the final Markdown once, keeps the logs until the user removes them, and returns the vault to ordinary Markdown authority. Neither direction changes a note's text on its own.
- **Measurements to record.** Log growth per hour of editing; time to merge a long offline divergence; memory and state size after garbage collection; materialization frequency and time; the delivery delay per provider (D109). Unmeasured items stay marked unmeasured.
- **Tests.** Convergence under reordered, duplicated, and delayed updates; two devices materializing the same state; unmarked external edits preserved; provider conflict copies not treated as external edits; block identity across a merge that moves a fingerprint; enabling and disabling collaboration round trip; a materialization that abandons its write when a new update or sync file arrives after the marker (D109). Undo across stores in collaboration mode is not tested until D108 is decided.
- **Exit:** offline edits converge; multiple devices can safely materialize the same state; external Markdown edits are never overwritten.

## 9. Interfaces and data flow

- Core owns parsing, schema validation, block identity reconciliation, property patching, formulas, and transfer verification. Tauri exposes typed commands and events; SolidJS uses generated bindings.
- Distinct types for Markdown revision and app revision. Property and block edits name stable IDs and the expected revision; Rust resolves byte spans from the current index.
- Typed schema and property read/save requests. Effective-property responses carry value, type, source, depth, origin, and diagnostics.
- Session ChangeSets carry source note and origin. Every mounted editor view carries its owning session identity; revision checks and save events are scoped to that note.
- Live-query subscriptions accept typed filters and formula IDs and return row deltas. They never accept raw SQL.
- **File format schemas (D117).** Every file a person declares in `.notes-app/` (schema annotations, predicates, task statuses, rules, views, layouts, the keymap, migrations, contexts, theme bindings, and `vault.json`) and the device-local `sync.json` has a JSON Schema in `spec/schemas/<name>.schema.json`. TOML rule files are checked after conversion to JSON. A schema describes shape only; meaning and cross-file checks stay in Rust. A test validates every Appendix B example and every test fixture of that kind against its schema, so an example, a fixture, and the parser cannot drift apart.
- Typed requests to read, validate, and save predicates, views, layouts, and the keymap. A view's write-back is a property patch request like any other (5.5).
- Typed requests to plan and apply migrations, run constructors, and compile context slices. The renderer never supplies a file path for a constructor; the core builds and validates it.
- Typed local IPC messages for the CLI; typed capability-scoped Host APIs for plugins.
- Canvas coordinates may use binary IPC. All other UI data stays typed.
- The renderer receives no SQL or formula-execution capability.

## 10. Test plan

**Transfer and safety**
- Source vault unchanged after import and after export; BLAKE3 verification, including an injected corruption.
- Spike ledger rows exist for every provider before D40 is promoted; conflict-copy patterns require an existing original with different content; network and FUSE filesystems take the conservative path.
- Sync-provider states: an evicted or dataless file is unavailable, not empty or deleted, and keeps its identity; bulk scans hydrate with bounded concurrency; conflict-copy names are flagged and never auto-deleted; two paths differing only by case are reported; a vault under two sync engines warns.
- Hidden files, `.obsidian` preservation, symlinks (skipped and never followed, including loops and links leaving the vault), no-overwrite naming including case-insensitive filesystems.
- Atomic block moves with a crash injected at every journal step; link healing for referrers, in-app resolution before rewrite, and external referrers.
- Backup: drafts item off by default, snapshot is consistent, restore asks first, `sync.json` and the index are never included.
- Read-only vaults (D66, D69): the in-memory index follows file changes, a dropped watcher event triggers a rescan, and Refresh forces one. An invalid or unwritable `vault.json` (D77) refuses writable open, leaves the file untouched, opens read-only under an in-memory ID, creates no path-keyed store, and "Back up and recreate" copies the old file aside.

**Identity and catalog**
- Layout equivalence (D40): the same event sequence written as one file per event and as segments, read through one reader, resolves to identical state, conflicts, and "sync incomplete" behavior.
- ID minting on separate devices; stable fingerprints after unrelated line shifts; matching after content edits with identity-transition events; duplicate fingerprints; transitive aliases; moves; duplicate authored anchors.
- Concurrent Make portable recovery; anchor collisions; placement per node kind.
- App-property revision conflicts scoped per `(entity, key)`; deterministic current value; resolution events.
- Catalog segments: torn last line, wrong `line_hash`, rollover at 500 events and 1 MiB, a closed segment never changing, per-event-file fallback accepted, provider spike matrix.
- Checkpoints at 1,000 events and 16 MiB; acknowledgements, pruning, retired devices, returning devices; restore-from-backup detection; sequence gaps; watcher write tokens.
- Vault identity: first-open mint, move keeps the index and drafts, copy prompt on a duplicate ID, backup always includes `vault.json`. Fallback locations: remote default triggers the prompt, no location opens the vault read-only with an in-memory index, no device ID, and a banner, and a declined picker is offered again on the next open. `sync.json`: malformed file ignored with a diagnostic, reload on change.

**Metadata and schema**
- All five merge modes (D103): `override`, `union`, `intersect`, `min`, and `max` over structural scopes, including a conflicted scope contributing nothing, an empty list under `intersect`, a wrong-typed scope ignored, and no value when no scope contributes. `nearest` is rejected as a mode name.
- YAML and inline values; nested scopes; heading property paragraphs; inheritance precedence; duplicate keys blocking inheritance; list union; storage-authority conflicts.
- Schema precedence (property selector, tag, folder), glob specificity, same-key diagnostics; selector operators (`equals`, `in`, `contains`, `exists`, `all`); nested-tag matching; a note matching two schemas through different property keys; a schema with no `match`; a vault that uses a different key name than the examples; concurrent schema branches, tie-break, resolution, working-file mismatch.
- Diagnostics never block saves.
- Each cache table (ancestry, effective properties, relation closure, promoted edges) equals its Appendix A view after full and incremental indexing; FTS5 results match a reference scan.
- The Appendix A harness (inheritance depth, conflicts, union, rollups, link metrics, alias resolution after a move, cycle guard) runs as a regression test.
- Cache refresh: incremental recompute equals full rebuild; benchmark records rebuild, per-edit, bulk, and writer latency.
- Resolution order (D85): an inherited authored value beats a derived value, a derived value beats a seed default, an `!unset` or a conflict in the chain stops derived values and defaults, and an authored value shadowing a derived one raises the hidden info diagnostic.

**Offsets and patching**
- ASCII, BMP, supplementary characters, CRLF, CR, LF, mixed endings, BOM, invalid UTF-8; rejection of non-boundary offsets; round-trip conversion with no drift.
- Byte-span edits preserving YAML comments, ordering, spacing, blank lines, and prose; task toggles; stale revisions.
- The YAML corpus (comments, blank lines, quoting, flow style, anchors, custom tags, key order) survives no-op and value patches with the chosen library.
- The offset map is immutable per revision; a multi-line edit followed by edits later in the file maps correctly; no automatic line-ending change on open, import, or save.
- Comrak/Lezer disagreement cases (lazy list continuation, tables, nested lists); parity between native and WASM Comrak builds.

**Formulas**
- Cache oracles (D104, D76): each cache table equals its Appendix A view, or its named code oracle for promoted edges, the FTS5 table, and the schema-match table, after full and incremental indexing, run with at least two different predicate keys. Closure respects `max_depth` and terminates on a cycle.
- Scopes for structural children, relational children, and tasks; `coalesce` and `if`; null and type errors; division by zero; `today()` and `days_between`.
- Cycles, including a block rollup over same-key child blocks; limits and the per-cell scan budget; empty-rollup info severity; self-link exclusion in `backlink_count`; relation mirrors and `children`; live-query deltas; `relational_children` with and without `x-notes.children`; `diagnostic_count` excludes guard and formula diagnostics; unavailable names compile to one error and `null` cells; the building state.

**Editor and live mirrors**
- Cursor-reveal decorations preserve Markdown, keep line heights stable, and leave IME composition alone.
- Block and multi-line decorations come from a state field; widget DOM is reused across `eq()` updates; atomic ranges skip hidden markers; a mode toggle waits for IME commit.
- Host edits save Note A; transclusion edits save Note B only; nested embeds route to their own sessions; cycle placeholders for A→B→A and self-embeds; sibling embeds stay independent.
- Slice mapping for edits before, inside, and after the target range, multiline and Unicode content, and a target moving or disappearing while a slice is open; split rejection.
- Shared undo, per-view selection, clean reload, dirty conflict, three-way compare.
- Undo across stores (D98): a typing step, an inspector edit of a Markdown value, and an app-value edit undo in the order done; an app-value undo appends a restoring event and never removes one; a stale undo (another device wrote the key) is refused with a notice, discarded, and the next Cmd+Z undoes the step below; a step with both parts is undone whole, with the app part first; an undo of a promote or demote interrupted by a crash leaves both copies, reported as the existing conflict, and a rerun finishes it; a transition batch is one step; a move value, promote, or demote is one step in its own note's history; a block move between notes is not a step and its block's app values follow it; and a note with no session has no history.
- Debounced `LiveDoc` on a large note; if incremental reparse ships, differential equality with a full parse on a corpus and on randomized edits, including fences, lists, tables, and front matter.
- Static mirrors: handoff to a live editor keeps selection and IME; task toggles patch without an editor; 50 mirrors scroll without unbounded view creation.
- Ten mirrors of one block converge; viewport-bounded mounting; checking off a task from a dashboard updates the source file and every open pane.

**UI and interaction**
- Inspector tiers and scope breadcrumb; pinned columns, cell navigation, and sticky aggregates; diagnostics triage with thousands of items; graph local neighborhood, predicate toggles, and level of detail.
- Property controls (enum, date, number, rating, list, note link) and inherited-value display; focus survives row recycling and sorting in virtualized grids, and screen-reader names stay stable; workspace save/restore; bounded virtualized DOM rows; keyboard popovers; `<dialog>` palette focus handling; drag ghosts.
- Anchor positioning and view transitions with and without support, including a webview with no element-scoped transitions.
- Pane themes stopping at transclusions, with and without `@scope`; token redeclaration; theme contrast validation; the editor styling probe criteria (W2a, D102): layer precedence against CodeMirror's unlayered styles, reach of custom properties, switching without writes, app classes on decorations, and one pane root's scope.
- Empty slots (D78): required and `prompt` fields show slots only when they have no effective value, Tab follows schema order, and an untouched slot leaves the file byte-identical.
- List controls (D82): item types survive a round trip, untouched items stay byte-identical, link lists use the note selector, and an unsupported `items` schema is read-only.

**Layouts and panels**
- Focus and writes (D105, D106): focusing a list or dock leaves the focused note unchanged; the most recently focused editor group supplies focus; before any `note` panel is focused there is no reference note; a burst of drags produces one write, a flush happens on close, and a file changed on disk shows a conflict.
- Layout files (D81): the Appendix B example loads, unknown members survive a rewrite, an unknown node type becomes a placeholder, and weights normalize.
- Fallback layout (D83): with every declared file deleted, the app opens with the editor, file tree, and a `record` panel that edits through the normal patch path.
- Layouts and keymap: hand edit reloads, unknown panel kind becomes a placeholder, duplicate chord diagnostic, a vault with every declared file deleted still opens.
- Initial layout (D94): no stored choice gives the fallback, one layout file is used, several keep the fallback and show the prompt, and a stored choice pointing at a deleted file returns to the fallback.
- Layout limits and weights (D92, D93): a layout over 1 MiB or deeper than 32 levels is not loaded and the previous layout stays, and an invalid weight takes the mean of valid siblings, or an equal share when none is valid.
- Docks (D86): a layout with a dock on each side lays out as declared, folded state is device-local and never written to the file, a strip shows one icon per panel with its badge count, and a dock for an already-used side is skipped with a diagnostic.
- Layout editor (D87): every tree operation works by keyboard, the preview writes nothing, Cancel restores the window, a file changed on disk since opening shows a conflict, deleting the active layout returns to the fallback, and the editor opens on the fallback layout and writes a first file.
- Panel kinds (D84): a `list` or `table` panel and the equivalent saved view render the same rows, "Save as view" from a panel writes a file that reproduces it, and a `list` panel whose source is a saved view behaves as a `view` panel.
- Panel sources and scopes (D88, D89): every valid source and scope loads, a panel missing either becomes a placeholder, `whole_vault` with a `focus` source is invalid, a pinned note survives an in-app rename and shows a relink placeholder after an external one, and a `list` or `table` panel draws the same rows as the equivalent saved view.
- Default fields (D96): a `list` panel shows `name` with `path` as secondary text; a `table` over rows that share one schema shows `name`, `path`, and at most four of that schema's properties with required ones first, skipping object-valued types; a `table` shows `name`, `path`, and `modified` before any property columns, and a `table` over mixed rows shows only those three; the default sort is name then path; no property key named `name` or `path` is confused with the intrinsic fields; and Save as view writes an explicit `fields` list that does not change when the schema does. Column and sort changes (D100) survive a restart, are keyed by layout and node ID, are dropped when the panel's `kind`, `source`, or `scope` changes in the layout file, do not sync, are not shared between two layouts that reuse a panel `id`, and are removed by Reset columns. `modified` (D97) is filled on first index, refreshed when the file changes on disk (including a touch with the same content), sorts numerically with empty values last, and is displayed in local time while the stored value stays UTC.
- Tree views (D90, D91): a note with two parents appears once at its shallowest depth, a cycle terminates with no repeated row, the "also under" marker lists the other parents, the order is deterministic, and a `whole_vault` panel reports the tree as invalid.

**Declared definitions**
- `extends`: order, override, cycle rejection, shared ancestors. Merge strategies per field. `!unset` in YAML and inline, and an empty or `null` value staying empty.
- Predicates: inverse and symmetric rows without Markdown writes; closure depth cap and cycles; cardinality, domain, and range diagnostics; undeclared links listed under their own name.
- `nearest`: closest-ancestor value, same-distance agreement and conflict, `max_depth` and scan bounds, cycle handling, use in a derivation rule and a view field.
- Dual-axis inheritance (deferred, D27): files that set `inherit_from` or `inherits` load, are ignored, and report an info diagnostic. When built: structural before `based_on`, depth cap, two-parent conflict, axis and source in the response.
- Derivation rules: authored value wins, derived conflict, dependency cycle disables only the rules involved, nothing written to Markdown.
- Storage: promote and demote with revision checks, both-stores conflict, `placement` defaults.
- Views: spec compiles to typed filters, write-backs go through the patcher, a stale revision conflicts, a fenced `view` block leaves the Markdown unchanged, "Save as view" round-trips. View blocks (D99): an inline spec with only `kind` and `source` draws with the D96 defaults, a `name` becomes the caption, an `id` is ignored with an info diagnostic, a missing board column field draws a placeholder naming it, `"focus"` means the containing note in Live Preview and in a transclusion, a hover preview is static and capped at 20 rows with the remainder counted, a static mirror draws the block static, and other tools see a plain code block.
- Shapes: each constraint type, `disjoint_with`, diagnostic placement. Seed defaults: lowest precedence, `!unset`, never written by the indexer.
- Transitions: guard evaluation, `require_input` in one patch, an external edit that breaks the edge table is reported and not reverted.
- Transition batches (D95): a Markdown batch is one patch, an app batch is one catalog event that a stale head rejects whole, and a mixed-storage edge is disabled with the fields named.
- Migrations: dry-run plan matches the applied result, dirty and locked notes skipped and reported, interrupted run resumes or rolls back, the `migration.apply` event prevents a second run, mixed line endings preserved.
- Constructors: path normalization and escape attempts, no overwrite, folder creation, inline block insertion, a skeleton with no generated IDs.
- Link disambiguation: completion ranking, bare-link resolution unchanged, ambiguity and alias-collision diagnostics; alias links stay unresolved with a piped-form fix; collisions across schemas with different `disambiguate_by` keys, evaluated per pair.
- `on_connect`: fixed and prompted predicate, one-entry skip, app-stored property, domain, range, and cardinality warnings, replace prompt, stale revision conflict.
- Task statuses: the Appendix B `tasks.json` loads and gives `task_progress` 1/3 for one task of each status, a `tasks.json` hand edit reloads, fallback with no file, undeclared character counts as open with an info diagnostic, excluded statuses leave the denominator.
- Promote and demote behave as move value with the same scope; `confirmation_required` writes nothing, a retry with a stale `replace_of` conflicts, the CLI needs `--replace`.
- Derivation errors: one error on the rule file, no per-note repeats, per-note warning for runtime failures, Computed section shows the reason.
- Move value across scope and placement: interrupted run leaves a storage-authority conflict that a rerun resolves; rejected when the destination already holds the key; a destination in another note is rejected with `cross_note_move` and nothing changes. External rename: app values orphaned, probable match offered, relink only on confirmation.
- Context slices: deterministic output across runs, hop and depth limits, character cut with the omission marker, app-closed reads, MCP off by default and read-only.
- Link promotion: links inside a matching scope become edges with provenance and links outside stay mentions; subtree reach through inheritance; embeds, code, and embedded slices excluded; authored and promoted duplicates merge; unresolved targets; self-links; `acyclic` and `cardinality` diagnostics on the link span; no prose is ever written.
- Placement across scopes (D70): block `frontmatter` and file `inline` each give one declaration diagnostic, refuse writes, and change no text.
- `nearest` sees only file-root values (D71): several block-level values in a candidate are ignored, a duplicated or conflicted root key skips that note with a diagnostic, and a seed default does not stop the walk.
- `requires_if` with `diagnostic_count` (D74): the condition cannot depend on its own shape diagnostic, while views, formulas, and guards still count it.
- Schema hint (D79): one constructor schema in the range is pre-selected, several are listed, none falls back to all, and nothing is created or written without confirmation.
- Extract block to note (D80): anchored and unanchored blocks, referrer, heading-link, and same-note link healing, a crash at each journal step, an open source session, and the heading kept in the source.

**Platform**
- Content security policy (D110): the built shell configuration has `'wasm-unsafe-eval'` in `script-src`, has no `'unsafe-eval'`, and loads the validator WASM from the app origin only. Spike and stage results carry one cell per platform (D107), and no claim names a platform with a `not run` cell.
- Windows translucency off by default and opt-in; Snap Layouts and titlebar drag with the declared capabilities; plugin limits: spin, allocate, large copy, blocked host call.
- WebGPU/WebGL fallback; native-material fallbacks; OS accent and titlebar adaptation; reduced transparency; rejected WASM capabilities; plugin resource limits.

**Sync and collaboration**
- Yrs convergence through file sync; same and different frontiers on two devices; provider conflict copies; stale projections; unmarked external edits preserved; remote updates without undo entries or echo; Yrs checkpointing.

**CLI**
- `session_dirty`; clean-session patches; app-open IPC delegation; app-closed locking and `index_busy`; parallel read-only queries; per-note bulk atomicity.

**Stage gates**
- Generated Host bindings are current; Rust formatting, lints, and tests pass; frontend typecheck and tests pass at each stage.
- Every Appendix B example and every declared-file fixture validates against its schema in `spec/schemas/` (D117).

## 11. Defaults and decision log

Decision numbers run from D1 to D117. D72 is not used, and numbers are never reassigned, so a reference to any D number stays valid.

### Defaults

- All supplied capabilities stay in the eventual product. The first functional milestone is reliable transfer, identity, metadata, and revision-checked editing (Stages 1–2).
- Performance targets stay unset until representative hardware and benchmark fixtures exist. Where a section says to record a measurement and set no target, the exit criterion is the recording, not a pass (D111).
- Initial collaboration uses the user's existing file-sync provider. Hosted sync is not a default requirement.

### Decision log (confirm or change)

- **D1** The durable source of a block ID is the catalog; SQLite stores it. This keeps IDs surviving an index rebuild.
- **D2** Schemas stay in `.notes-app/schemas/`; there is no `.vault/` directory.
- **D3** Computed fields use the bounded expression language only. Schema SQL is never executed.
- **D4** Cross-note embeds are written `![[Note#^id]]`; `![[#^id]]` means the same note, as in Obsidian. Inserting an embed writes or reuses a portable anchor, so generated IDs never appear in Markdown.
- **D5** Virtualization uses the repo's TanStack Virtual with a bounded DOM, not a custom fixed pool of 40 nodes. Revisit if profiling shows node churn.
- **D6** Live Preview reveals markers on every line touched by a selection range (line granularity), not only inside the active span.
- **D7** Live mirrors mount editors only near the viewport. There is no limit on mirror count. Static-until-focus mounting replaces this if the Stage 4 spike validates it (7.3).
- **D8** There are no named or built-in workspace modes. Which layout is active, open tabs, zoom, and window geometry are device-local (D31).
- **D9** Structural morphing renders editable slices of the same session. This is a proposed approach to validate in a spike.
- **D10** Schema precedence is by selector class: property selectors, then tag, then folder. Folder-before-tag, which an earlier draft used, is not the order. The property key is declared by each schema (D59).
- **D11** Inline spans are not a separate scope. A heading gets properties from a property-only paragraph directly after it.
- **D12** A duplicate key in a scope blocks inheritance instead of falling through to a parent value.
- **D13** Mixed line endings are supported through a per-line terminator table, replacing an earlier draft's read-only mode. BOM is preserved. Invalid UTF-8 opens read-only.
- **D14** The 10,000-row limit applies per result cell. Queries stream.
- **D15** Task defaults: `x`/`X` is complete; statuses are configurable; cancelled-style statuses can leave the denominator. Where statuses are declared is D53.
- **D16** Slice-split validation uses the same Comrak build compiled to WASM by default; the Stage 4 spike decides between it and IPC with optimistic apply and revert.
- **D17** A nested transclusion uses the target note's theme, never the host pane's.
- **D18** Headings carry no authored anchors; they are addressed by heading path in Markdown.
- **D19** External moves are suggested for confirmation and never auto-healed.
- **D20** Self-links do not count toward `backlink_count`.
- **D21** The grammar gains `min`, `today()`, and `days_between` so rules like `due < today()` work.
- **D22** Milestone 1 ships on the current editor. Property controls are disabled while the open note has unsaved edits.
- **D23** CodeMirror is styled through custom properties and our own class names because its built-in styles are unlayered.
- **D24** Theme load enforces WCAG AA contrast on text/surface pairs.
- **D25** Declare, don't hardcode. No core code names a type, property, predicate, view, or panel. They live in `.notes-app/` files, and code supplies primitives only. The interop keys `tags` and `aliases` are the only property names code recognizes. The intrinsic file fields (D96, D97) are not properties.
- **D26** Predicates live in `.notes-app/predicates.json`, not `.vault/` (D2). Domain and range name schema IDs rather than values of one fixed key. `mirror` stays as shorthand for an inverse.
- **D27** Inheritance may gain an optional second axis through predicates marked `inherits`, with structural resolution first. Deferred past Stage 3; revisit only if `nearest` and derivation rules prove insufficient (5.1, D54).
- **D28** `!unset` is the clearing sentinel (quoted in YAML). Empty and `null` values are not clears, so existing Obsidian vaults are unaffected.
- **D29** Derivation rules produce read-only virtual properties. Authored values always win, and nothing is written to Markdown.
- **D30** Views are specs that compile to typed filters. Every write-back goes through the revision-checked property patcher. Fenced `view` blocks are optional and leave Markdown unchanged.
- **D31** Layouts and the keymap are files and sync with the vault. The active layout, open tabs, zoom, and geometry stay device-local. A minimal fallback layout and the default keymap live in code.
- **D32** Schemas can `extends` other schemas. Fields can choose `placement` and be promoted or demoted between the note and the app. Write policies touch only text the app is writing.
- **D33** Shapes and transitions are schema declarations evaluated in Rust. They produce non-blocking diagnostics and disable controls, but never block a save or revert an external edit.
- **D34** A schema `default` is a seed default: lowest precedence, clearable with `!unset`, written to Markdown only by a constructor. Derivations stay separate and read-only.
- **D35** Migrations are dry-run first, journaled, revision-checked per file, and resumable. They are not atomic across files, because a plain filesystem cannot offer that. A `migration.apply` event records each run.
- **D36** `disambiguate_by` ranks completions and flags ambiguity. It never changes where an existing link points, so a vault resolves the same in other Markdown tools.
- **D37** Constructors only create or insert. They never overwrite, never leave the vault, and run no code.
- **D38** Context slices are read-only, deterministic, and bounded in characters. The MCP server is optional, local, read-only, and off by default.
- **D39** Link promotion is declared per predicate and selected by an expression over effective properties or by enclosing heading. It is read-only and never rewrites prose, every edge records where it came from, and the app names no predicate or scope.
- **D40** Catalog events are appended to per-device NDJSON segments with a per-line hash, replacing one file per event. Proposed; a sync-provider spike gates it, with the old layout as the fallback. Both layouts are read by one reader and one shared fixture suite, so they cannot drift: a test writes the same event sequence once as one file per event and once as segments, and requires the same resolved state, the same conflicts, and the same "sync incomplete" behavior.
- **D41** Line endings are never normalized automatically or by nudge, and collaboration state is never written into a note's Markdown. External edits during collaboration go through an explicit three-way compare.
- **D42** The indexer maintains real cache tables (ancestry closure, effective properties, relation closure, promoted edges) and an FTS5 table. The Appendix A views remain the reference and test oracle.
- **D43** Inspector, table, graph, and diagnostics presentation follows the tiering and level-of-detail rules in 5.3, W1, and W6. All of it is driven by declarations, with no property or predicate named in code.
- **D44** `LiveDoc` is debounced and the split check is slice-local. Incremental reparse is allowed only if profiling requires it and a differential test against full parse passes.
- **D45** The bundled SQLite must contain the WAL-reset fix. The accepted releases are exactly 3.51.x from 3.51.3 on, and 3.53.0 and later. Everything else is refused, including every 3.52 release (3.52.0 is the only one, and it was withdrawn) and anything below 3.51.3. A later 3.52 release is accepted only by a decision. The check compares major, minor, and patch numbers, and a test table covers 3.51.2, 3.51.3, 3.51.4, 3.52.0, 3.52.1, 3.53.0, and a later 3.x release. Version is asserted at startup and in CI. The index and its WAL never live in a synced folder. Tuning pragmas beyond the safe profile come from Stage 2 benchmarks.
- **D46** The front-matter writer is chosen by a corpus test, never by assumption. `serde_yaml` and `yaml-rust` are not used for writing. `!unset` stays a quoted string, so no YAML tag is needed.
- **D47** An evicted or placeholder file is unavailable, not empty and not deleted. Scans are metadata-first and hydrate on demand with bounded concurrency. Conflict-copy files are flagged and never resolved automatically.
- **D48** Windows translucency (Mica, Acrylic, blur) is off by default and opt-in, because of documented resize and drag cost. macOS vibrancy is on by default.
- **D49** Plugin CPU limits use epoch interruption by default, with memory, table, and instance caps and timeouts on host calls. Fuel is for deterministic replay only.
- **D50** The SQLite version rule is a floor, not a pin. It applies to every app-owned SQLite file. A store that cannot be rebuilt from files uses `synchronous = FULL`. Sync-root detection is best-effort, and the guarantee is the default location plus refusing paths inside the vault.
- **D51** Provider results go in a ledger, and D40 stays proposed until every provider has a row. Conflict-copy patterns are data with shipped defaults, and a match also needs an existing original with different content. Platforms without a placeholder flag use the conservative read path.
- **D52** Scope and placement are separate. Moving a value is journaled, revision-checked, not atomic across stores, and stays inside one note. Notes have catalog entity IDs, so app values follow in-app renames, and external renames are confirmed by the user.
- **D53** Task statuses are declared in `.notes-app/tasks.json`, with a small code fallback (`x` or `X` complete, everything else open).
- **D54** The second inheritance axis (D27) is deferred past Stage 3. Stage 3 builds structural inheritance plus `nearest` (D60), and the response shape reserves `axis`. Revisit D27 only if a concrete case remains that derivations and `nearest` cannot cover.
- **D55** The app has no default relational-children predicate. Schemas bind one with `x-notes.children`, or formulas name a predicate with `incoming` and `outgoing`. Unresolvable names are one compile-time error, and `diagnostic_count` excludes diagnostics from formulas and guards.
- **D56** `on_connect` writes an edge from the drag origin through the predicate's property, with warnings and a replace prompt where needed.
- **D57** Bare links never resolve through aliases. Alias collisions are decided per pair across both schemas' keys.
- **D58** Relation-cache refresh is incremental within `max_depth`, and the Stage 3 benchmark decides eager or lazy closure per predicate.
- **D59** Each schema declares its own match selectors (property, tag, folder, `all`). The app names no matching property, and `tags` and `aliases` are the only interop keys code recognizes.
- **D60** Stage 3 adds `nearest("<predicate>", "key")` as the declarative substitute for the second inheritance axis (5.1, D54).
- **D61** Declared sync roots and custom conflict-copy patterns live in the device-local `sync.json`, never in the vault, because paths differ per device. The unsaved-draft backup is an optional item in the same backup command, off by default. The data-model backup option covers schemas, predicates, and task statuses.
- **D62** Promote and demote remain as shortcuts for the placement-only case of move value, on one shared code path.
- **D63** Replacing a one-value relation is two-step: `confirmation_required`, then a retry carrying `replace_of` with the value the user saw. The core keeps no pending state.
- **D64** Derivation-rule compile errors are reported once on the rule file. Per-note failures yield no value and a warning on that note, summarized in the Problems view.
- **D65** Windows network drives and UNC paths are "possibly remote": a vault there runs in the conservative mode with a warning, and the index and draft store are refused there.
- **D66** If the default local data directory is remote or unwritable, the app offers a folder picker once per session and remembers a chosen folder in `sync.json`. A decline is not stored. With no usable folder the vault opens read-only with an in-memory index, no device ID, and no writes of any kind, and shows a banner.
- **D67** A vault has a synced `vault_id` in `.notes-app/vault.json`. Per-vault device-local stores (index, drafts, device ID and counters, rewrite journal) are keyed by it and `sync.json` stays device-wide, so a moved vault keeps its index and drafts, and drafts can be restored across devices. Same-ID duplicates on one device prompt a copy-or-move question.
- **D68** `sync.json` is edited by hand in Stage 1. It is validated on load; a malformed file is ignored with a diagnostic and the defaults apply, and a change reloads without a restart. A settings screen is optional later work.
- **D69** A read-only vault (D66) keeps its in-memory index current: the file watcher and incremental parse still run, applied to the in-memory database by an in-process updater. Overflow or a dropped event triggers a full in-memory rescan, and Refresh forces one. The persistent writer thread, drafts, catalog, device ID and all vault writes stay off.
- **D70** Block-scope `frontmatter` and file-scope `inline` placements are not representable. A field declared with one gets a non-blocking diagnostic on its declaration, writes to that combination are refused, and no existing text changes. The declaration must change to a representable placement (5.1).
- **D71** `nearest` and `property("key")`-style reads see effective values at the file-root scope of a candidate note: authored Markdown and app values at the root, derived values (D29) and virtual relation mirrors. Block-scope values are never candidates, however many a note has, because `nearest` walks notes and not blocks. Structural inheritance adds nothing at the root, since the root has no scope above it. A file-root key that is duplicated or in storage conflict (D12, D32) has no effective value, so that note is skipped with a diagnostic and the walk continues. Seed defaults (D34) do not count as a value when looking for the closest note, because they are unasserted. The cycle check and same-distance conflict rule apply to all of them (D60).
- **D73** The Workbench design artifact is a reference for workspace and layout behavior only (W1). Other screens follow the roadmap. Its layout JSON field names and `when` rules are proposals, not a spec, and any frame-level difference is recorded in the final review.
- **D74** Shape conditions (`requires_if`) evaluate `diagnostic_count` without shape diagnostics, extending D55's exclusion list, so a condition cannot depend on its own result (5.2, 6.1).
- **D75** Migrations (5.8) are built in W5 and constructors (5.9) in W1. Neither is part of Stage 2 closeout.
- **D76** The Rust integration test that compares the cache tables with their oracles (the Appendix A views, or the named code oracles of D104) after full and incremental indexing is the required regression harness. It runs every comparison with at least two different predicate keys. No `work/test_schema.py` is needed.
- **D77** `.notes-app/vault.json` is the only source of the vault ID (D67). If it is missing in a writable vault, the app creates it. If it is present but invalid, or it cannot be written, the app refuses a writable open and opens the vault read-only (D66, D69) with a banner naming the cause. There is no path-keyed local store and no fallback ID derived from the path. An invalid file is never overwritten silently. The banner offers "Back up and recreate", which copies the bad file aside, writes a new `vault.json` with a new ID, and warns that drafts and per-vault state stored under the old ID will not reattach. A read-only session uses an in-memory vault ID that is never persisted.
- **D78** `required` fields and fields with `x-notes.prompt: true` render at once in the inspector as empty, tab-navigable slots when a schema matches and the field has no effective value (5.3). Slots are interface only: nothing is written until a value is entered, a skipped slot never blocks a save, and `prompt` adds no diagnostic. Inherited, derived, and seed-default values count as values.
- **D79** Clicking an unresolved link that is the value of a typed predicate property, or sits in a promoted scope, passes the predicate's `range` schema list to the constructor as a hint (5.9, 6.1). One constructor schema in the hint is pre-selected, several are listed first, and nothing is created without confirmation or written to the link text.
- **D80** "Extract block to note" (5.9) creates a new note through a constructor, moves the block and its descendants with their anchors, rewrites anchor references through the 5.7 healing path plus heading-path links into the subtree, and leaves `![[New Title]]` in the source. A heading keeps its own line in the source so heading links stay valid. It shares the 5.7 journal and crash rules and is built with the constructors in W1 (D75).
- **D81** The serialized layout shape is option A: `format`, `id`, optional `name`, and `root`. Nodes have `id` and `type` (`split` or `tabs`). `split` has `direction` (`row` or `column`) and `children`, each child carrying a `weight`. `tabs` has `panels`, each with `id`, `name`, `kind`, `source`, and `scope`. Unknown members are preserved and unknown node types become placeholders. The Appendix B example uses this shape, and the Workbench names remain proposals (D73).
- **D82** The inspector response exposes the declared `items` schema subset for list fields and distinguishes a scalar link from a link list. It renders type-aware item controls (option B), writes items with their declared types, leaves untouched items byte-identical, and shows unsupported item schemas read-only with "Edit in source". There is no raw JSON editor and no coercion to text.
- **D83** The inspector is the `record` panel (D31). The in-code fallback layout is the editor, the file tree, and a `record` panel following focus, and Stage 2 builds the panel renderer with a minimal fixed host for those three kinds. No temporary host is needed, and W1 later adds declared layouts and the other kinds around the same renderer.
- **D84** `list` and `table` panels are shorthand for an in-memory view of their `source`, drawn by the same renderer as saved views, with "Save as view" available. `view` panels draw a saved view by ID with its own kind. `note` and `record` are separate renderers, and `canvas` is for W6. The default fields of the in-memory views are D96.
- **D85** An authored value, whether on the scope itself or inherited from a parent scope, beats a derived value (D29), and a derived value beats a seed default (D34). A conflict or an `!unset` stops the search before derived values and defaults apply.
- **D86** A layout may declare `docks`, named edge containers (`left`, `right`, `top`, `bottom`, one per side) with a fractional `size`, an optional `strip`, and a panel tree as `root`. They fold to an icon strip with optional badge counts. Fold state is device-local, and the app ships no dock and names none.
- **D87** The layout editor is a dialog opened by `layout.edit`, not a panel kind or a mode. It has a tree, a generated property form, a live preview on a copy, a JSON view, and a list of layout files. It writes through the layout writer and never overwrites a file that changed on disk. Layout switch rules stay proposed.
- **D88** Every panel has both `source` and `scope`, with no kind-specific defaults. A panel missing either becomes a placeholder with a diagnostic. Appendix B examples include both on every panel.
- **D89** Panel `source` is `"focus"` or a selector object (`folder`, `tag`, `view`, `links_to`, `links_from`). Panel `scope` is `"follows_focus"`, `"whole_vault"`, or `{ "pinned": "<note entity ID>" }`. The scope supplies the reference note that `"focus"` and tree roots resolve against, and sources hold no expressions.
- **D90** A tree view draws a note with several parents once, at its shallowest depth under its first parent (breadth-first, then `sort`, then path). Repeated edges and cycles are not drawn. An "also under N" marker and the inspector list the other parents.
- **D91** A tree view's root is its panel's reference note, so trees work in `follows_focus` and `pinned` panels and are invalid in `whole_vault` panels.
- **D92** Layout files over 1 MiB or nested deeper than 32 levels are reported as unreadable and not loaded, never truncated. The device keeps its previous layout or the fallback.
- **D93** An invalid child weight takes the mean of the valid sibling weights and reports a diagnostic. If none is valid, all children share equally.
- **D94** With no stored choice, or a stored layout that is gone, a device uses the in-code fallback, except when the vault has exactly one layout file, which is used. With several, the fallback stays and a non-blocking prompt offers the choice. No layout name is built in.
- **D95** A transition batch is written only when its field and `require_input` fields share one storage: one revision-checked Markdown patch, or one `property.set` catalog event carrying every key for the entity. A mixed-storage edge is disabled with the differing fields named.
- **D96** An in-memory `list` or `table` view derives its fields from the rows and declarations. The only built-in fields are the intrinsic file fields `name`, `path`, and (D97) `modified`, written `{ "file": "name" }`. A `list` shows `name`. A `table` shows `name`, `path`, `modified`, and up to four properties of the one schema that applies to every row, required first, skipping object-valued types. It sorts by name then path. Save as view writes the columns as an explicit list.
- **D97** `modified` is the third intrinsic file field. It is the filesystem's modified time, stored as `files.modified` (UTC milliseconds), refreshed with the file's stat, read-only, and never claimed to be the time of the last edit. There is no `created` field. Adding a further intrinsic field needs a new decision.
- **D98** Cmd+Z undoes the last step in a note's session whichever store it touched. A step is a text part, an app part, or both, in one ordered history. Undoing an app value appends a restoring event, checked against the heads the edit wrote, and a stale step is refused, discarded with a notice, and does not block earlier steps. A step with both parts is undone whole, app part first. Undoing a move, promote, or demote is the reverse journaled move. A move value stays inside one note and so inside one history, and a move to another note is rejected with `cross_note_move`. A note with no session has no history.
- **D99** A `view` fenced block holds a saved view's ID or an inline JSON spec that needs only `kind` and `source`, with no `id` and an optional `name` shown as a caption. Omitted members take the in-memory defaults (D96). `"focus"` in a block means the note that holds the block. Blocks draw in Live Preview (interactive), in transclusions (live or static as the mirror is), and in hover previews (static, first 20 rows). They do not draw outside the app, and no rendered-HTML output is planned.
- **D100** A panel's column and sort changes persist on the device across restarts, in workspace state, keyed by layout `id` and node `id`, and stored with a hash of the panel's `kind`, `source`, and `scope` so a changed panel drops them. They never sync, and Reset columns removes them. Local state in general is keyed the same way and is not shared between layouts. A view block's changes last only for the session.
- **D101** Two agent-facing companions sit beside this roadmap: `docs/how-the-app-works.md` (the design in plain words, with worked examples) and `docs/build-playbook.md` (slice order, recipes, definition of done). Both are guidance and decide nothing. This roadmap wins any disagreement, and each stage's "In plain words", "Build order", and "Done when" lines are summaries of the text below them. Agents may not edit this file. A slice that the playbook lists but this file does not approve is not built.
- **D102** D23 has two parts with two owners. The styling mechanism (custom properties, app class names, CodeMirror's unlayered built-ins) is confirmed by the editor styling probe in W2a, which records results in `docs/spikes/editor-styling.md` and must have a result before Stage 3 UI work starts. The decoration and IME behaviors of 7.5 are confirmed in the Stage 4 spike, and 7.1 lists them one by one. Neither part waits for the other. D23 stays decided. A failing probe criterion reopens it, and the approach is never changed without a recorded decision.
- **D103** The merge modes are `override`, `union`, `intersect`, `min`, and `max`, in 5.1, in the schema `merge` annotation, and in Appendix A's `field_rules.merge_mode`. `nearest` is not a mode name, because it names the formula function (D60). A scope with a duplicate-key conflict contributes nothing to a combining mode and carries a diagnostic. `min` and `max` apply to number, date, and datetime fields. The reference index stores date and datetime values as ISO 8601 text, with datetimes in UTC, so that they compare chronologically as text. Appendix A defines each mode as a view, and its sample-data harness covers all five.
- **D104** Every cache table has a named oracle. Appendix A holds SQL views for ancestry, effective values in all five merge modes, task rollups, link metrics, relation edges, and relation closure. Three caches have no SQL view and use a named code oracle instead: promoted edges (an evaluator over the fixture that shares no code with the indexer, built in the same slice as the cache), the FTS5 table (a plain scan of note text), and the schema-match table (the Rust selector evaluator run over the fixture). Appendix A has no view with a predicate key written into it: `relational_children(p)` and `incoming(p)` are the edge view with the key as a bound parameter. Stage 3's exit criterion is measured against these oracles.
- **D105** The focused note is the note shown by the most recently focused `note` panel. Focus in a panel of any other kind, or in a dock, does not change it, so clicking a row in a list leaves the reference note as it was. When a layout has several editor groups, the most recently focused one supplies it. Before any `note` panel has been focused there is no focused note, and panels that follow focus have no reference note until one is.
- **D106** A change to a layout file made by dragging or resizing is written after about half a second with no further change, and once more when the window closes. It is never written on every pointer move and never held back until an explicit Save. The Save in the layout editor (D87) still writes at once. A write that finds the file changed on disk shows the conflict and does not overwrite (invariant 7). The half second is a starting value, tuned in the W1 audit.
- **D107** Results and completion claims are per platform. A spike or stage that was run on one operating system is reported as done on that system only. The Stage 4 spike report holds a table of criterion by platform (macOS with WKWebView, Windows with WebView2, Linux with WebKitGTK), each cell `not run`, `pass`, `fail`, or `partial`, and a `partial` cell says what was and was not covered. IME criteria are `pass` only when run with a real input method on that platform, and a simulated composition is `partial`. The 7.1 gate is passed on a platform when every cell for it is `pass`. A statement that Stage 4, or a W2b platform behavior, is done names the platforms whose cells pass, and a platform with a `not run` cell is not claimed.
- **D108** D98 is specified for vaults with collaboration off. With collaboration on (W7), Yrs holds the text and a step's text part would be a Yrs transaction, and how a step with both parts then undoes is not decided. W7 step 3 does not start until it is, and D98 is not extended to collaboration by implication. The questions and one untested proposal are in W7.
- **D109** The five-second quiet period before a device materializes Markdown from Yrs state (W7) is a starting value and has not been measured. It is a named constant in code, not a user setting. The W7 spike measures, for each provider in the sync ledger (D51), the delay between a device's last local observation and the last delivery of a sync file, and the constant changes only by a later decision that cites those numbers. Quiet time does not protect a file; the hash check does, because a projection replaces a Markdown file only when the file's current hash matches a known marker. A premature write therefore costs churn and possible provider conflict copies, and cannot replace an unmarked external edit. To keep that cost down, the device checks again after writing the marker and before replacing the file, and abandons the write if a new Yrs update or incoming sync file has appeared.
- **D110** The Stage 4 spike found that the WASM split check of D16 needs `'wasm-unsafe-eval'` in the `script-src` of the app's content security policy. The policy is set explicitly in the shell configuration, because the default is not assumed to allow it. It lists `'wasm-unsafe-eval'` and does not list `'unsafe-eval'`. The WASM module is the app's own bundled file, loaded from the app's origin and never fetched from elsewhere. This grants nothing to extensions, whose sandbox and capabilities are separate (W4). If a target refuses the directive, D16's IPC alternative is the fallback, and using it is a new decision. A test reads the built configuration and fails if `'wasm-unsafe-eval'` is missing or `'unsafe-eval'` is present.
- **D111** A section that says to record a measurement and set no target (D14, D58, and the W3 and W6 measurements) has the recording as its exit criterion: a figure in the named file, with the hardware and fixture it was measured on. It does not claim a pass or a fail. A target exists only when a later decision sets one and cites the recorded figures. Until then the stage may be reported as functionally done with performance unmeasured.
- **D112** The keymap file is an ordered array of `{ key, command, when }` bindings with hyphen-joined chords, as set out in the keymap file contract (W1). The Appendix B example follows it. Any later format change goes through a decision and changes the contract, the schema, the example, the parser, and the tests together.
- **D113** Theme choice is declared in `.notes-app/themes/bindings.json` as ordered selector bindings in the schema `match` form, first match wins, then `default`. The app recognizes no `theme` property (D25).
- **D114** Block morphing is declared by `[[morph]]` entries in rule files, matched by a `when` expression over the heading block's effective properties. The app provides the morph kinds and reads no `view` property (D25).
- **D115** Where translucency is used (behind sidebars and titlebars, not behind the editor or text-dense panels) is a default carried by the token files, not a fixed rule. A theme may change it, and contrast validation (D24) still applies. D48's Windows default is unchanged.
- **D116** W2b (themes, scopes, and native shell) moves ahead of W4 and W3 in the recommended order, because the look of the app depends on it and nothing in W2b waits for extensions.
- **D117** Every declared file format has a JSON Schema in `spec/schemas/`, and a test validates the Appendix B examples and the test fixtures against it (section 9).

### Open questions

An open question has no recorded answer. Each one says what it blocks, and one that blocks nothing stops no work in progress.

- Do NDJSON segments survive the target sync providers (D40)? The spike ledger (D51) answers it, and no provider has a result yet. **Blocks:** promoting D40 only; Stage 1 does not depend on it. It needs a person with an account on each provider, because an agent cannot run it.
- Is the second inheritance axis (D27) still needed after Stage 3, given `nearest` and derivation rules? **Blocks:** nothing.
- Should block identity in shared Yrs documents use relative positions (W7)? **Blocks:** W7 step 6.
- Which target webviews (WKWebView versions, WebKitGTK) support `@scope`, anchor positioning, and scoped view transitions? Feature detection covers the gap, but support determines how much fallback code is needed. Known so far: element-scoped view transitions exist only in Chromium 147 and later, and `@scope` and anchor positioning are in Safari 26 and later. Nothing was found for WebKitGTK or for WebGPU on Linux, so runtime probes (`@supports` and a WebGPU adapter probe) are required, not optional. **Blocks:** nothing; feature detection covers the gap.
- Concrete OS APIs for accent color, titlebar button order, and Snap Layouts (W2b platform spike). **Blocks:** W2b native shell, before any native shell promise.
- Layout switch rules (`when`) on a layout, drawn from the keymap condition set with an "ask me" default (W1). **Blocks:** nothing; a person switches layouts by choosing one.
- How does a step with both a text part and an app part undo when collaboration is on and Yrs holds the text (D108)? The questions and one proposal are in W7. **Blocks:** W7 step 3.
- Windows (WebView2) and Linux (WebKitGTK) results for the Stage 4 gate are `not run` (D107). **Blocks:** any claim that Stage 4 is done on those platforms.
- Section 0 and D101 name `docs/how-the-app-works.md`, which is not in the repository yet. **Blocks:** nothing; until it is added, agents start from `AGENTS.md` and the build playbook.

## Appendix A — Reference `schema.sql`

Derived index sketch. The statements below were executed against SQLite 3.53 with sample data covering inheritance depth, duplicate-key conflicts, all five merge modes (union and intersect over lists, min and max over numbers and dates, a conflicted scope contributing nothing, an empty list, and a wrong-typed scope that is ignored), task rollups, link metrics, relation edges with inverse and symmetric rows, bounded transitive closure with a cycle, queries over two different predicate keys, alias resolution after a block move, and the ancestry cycle guard. Predicate push-down into `block_ancestry` is checked during the Stage 2 benchmark; if plans degrade at vault scale, the indexer maintains the same rows in a closure table with the same name and columns. The same applies to `effective_properties` and the relation closure (6, D42), with the views kept as the test oracle. Promoted edges, the FTS5 table, and the schema-match table have no view here; each has a named code oracle (D104).

```sql
-- Derived, rebuildable index. Never the source of truth.
-- Reference sketch for the roadmap (Appendix A). Validated by the Rust integration test that compares the live cache tables with these views after full and incremental indexing (D76).
PRAGMA foreign_keys = ON;

CREATE TABLE files (
  file_id       INTEGER PRIMARY KEY,
  path          TEXT NOT NULL UNIQUE,            -- vault-relative, NFC, '/' separators
  revision      INTEGER NOT NULL,                -- Markdown revision the rows below describe
  content_hash  BLOB NOT NULL,                   -- BLAKE3 of the file bytes
  modified      INTEGER,                         -- filesystem mtime, UTC milliseconds; NULL if the stat was unreadable (D97)
  line_endings  TEXT NOT NULL CHECK (line_endings IN ('lf','crlf','cr','mixed'))
);

CREATE TABLE blocks (
  block_id    TEXT PRIMARY KEY,                  -- catalog-minted '<device_id>:<counter>'
  file_id     INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  parent_id   TEXT REFERENCES blocks(block_id) DEFERRABLE INITIALLY DEFERRED,  -- NULL = child of file root
  kind        TEXT NOT NULL CHECK (kind IN
                ('heading','paragraph','list_item','task','quote','callout','table','code','other')),
  ordinal     INTEGER NOT NULL,                  -- sibling order
  anchor      TEXT,                              -- authored ^id without the caret
  byte_start  INTEGER NOT NULL,                  -- UTF-8 byte span at files.revision
  byte_end    INTEGER NOT NULL CHECK (byte_end >= byte_start)
);
CREATE UNIQUE INDEX blocks_anchor ON blocks(file_id, anchor) WHERE anchor IS NOT NULL;
CREATE INDEX blocks_parent ON blocks(parent_id);
CREATE INDEX blocks_file   ON blocks(file_id, ordinal);

-- Immutable alias edges from the catalog; the indexer maintains the transitive closure here.
CREATE TABLE block_aliases (
  alias_id      TEXT PRIMARY KEY,
  canonical_id  TEXT NOT NULL
);

-- A reference ID (generated, alias, or canonical) resolves to the block's CURRENT file.
-- Moving a block only changes blocks.file_id; every reference follows.
CREATE VIEW block_resolution AS
SELECT b.block_id AS ref_id, b.block_id, b.file_id FROM blocks b
UNION ALL
SELECT a.alias_id, b.block_id, b.file_id
  FROM block_aliases a JOIN blocks b ON b.block_id = a.canonical_id;

CREATE TABLE properties (
  property_id  INTEGER PRIMARY KEY,
  file_id      INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  block_id     TEXT REFERENCES blocks(block_id) ON DELETE CASCADE,   -- NULL = file scope
  key          TEXT NOT NULL,                    -- normalized key
  origin       TEXT NOT NULL CHECK (origin IN ('frontmatter','line','span','catalog')),
  value_type   TEXT NOT NULL CHECK (value_type IN
                 ('text','number','boolean','date','datetime','link','enum','list')),
  value_text   TEXT,
  value_num    REAL,
  value_json   TEXT CHECK (value_json IS NULL OR json_valid(value_json)),  -- lists, link targets
  span_start   INTEGER,                          -- UTF-8 byte span of the VALUE only (NULL for catalog)
  span_end     INTEGER,
  conflict     INTEGER NOT NULL DEFAULT 0 CHECK (conflict IN (0,1)),       -- 1 = duplicate in scope
  CHECK ((span_start IS NULL) = (span_end IS NULL))
);
CREATE INDEX properties_block ON properties(block_id, key);
CREATE INDEX properties_file  ON properties(file_id, key) WHERE block_id IS NULL;

-- Per-file field rules resolved from schemas by Rust (property selector > tag > folder).
CREATE TABLE field_rules (
  file_id     INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  key         TEXT NOT NULL,
  value_type  TEXT NOT NULL,
  merge_mode  TEXT NOT NULL DEFAULT 'override' CHECK (merge_mode IN ('override','union','intersect','min','max')),  -- the names in 5.1 (D103)
  storage     TEXT NOT NULL DEFAULT 'markdown' CHECK (storage IN ('markdown','app')),
  schema_id   TEXT,
  PRIMARY KEY (file_id, key)
) WITHOUT ROWID;

CREATE TABLE diagnostics (
  diagnostic_id INTEGER PRIMARY KEY,
  file_id       INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  block_id      TEXT,
  property_id   INTEGER,
  code          TEXT NOT NULL,
  severity      TEXT NOT NULL CHECK (severity IN ('error','warning','info')),
  message       TEXT NOT NULL,
  span_start    INTEGER,
  span_end      INTEGER
);

-- Reference definition of ancestry (a block and every ancestor). Depth-guarded against corrupt data.
-- If query plans do not push predicates into the CTE at vault scale, the indexer maintains the same
-- rows in a closure table with the same name and columns.
CREATE VIEW block_ancestry AS
WITH RECURSIVE walk(block_id, ancestor_id, depth) AS (
  SELECT block_id, block_id, 0 FROM blocks
  UNION ALL
  SELECT w.block_id, b.parent_id, w.depth + 1
    FROM walk w JOIN blocks b ON b.block_id = w.ancestor_id
   WHERE b.parent_id IS NOT NULL AND w.depth < 256
)
SELECT block_id, ancestor_id, depth FROM walk;

-- Every property row that could apply to a target block: its own scope, each ancestor, then the file.
CREATE VIEW property_candidates AS
SELECT a.block_id AS target_id, p.key, p.property_id, a.depth AS depth
  FROM block_ancestry a JOIN properties p ON p.block_id = a.ancestor_id
UNION ALL
SELECT b.block_id, p.key, p.property_id,
       1 + (SELECT MAX(x.depth) FROM block_ancestry x WHERE x.block_id = b.block_id)
  FROM blocks b JOIN properties p ON p.file_id = b.file_id AND p.block_id IS NULL;

-- merge_mode 'override' (and any key with no field rule): the nearest scope wins. A scope with a duplicate-key
-- conflict yields NULL and does NOT fall through. For the four combining modes read the two views below instead.
CREATE VIEW effective_properties AS
WITH ranked AS (
  SELECT c.target_id, c.key, c.property_id, c.depth,
         ROW_NUMBER() OVER (PARTITION BY c.target_id, c.key
                            ORDER BY c.depth, p.conflict DESC, p.property_id) AS rn
    FROM property_candidates c JOIN properties p ON p.property_id = c.property_id
)
SELECT r.target_id, r.key, p.value_type,
       CASE WHEN p.conflict = 1 THEN NULL ELSE p.value_text END AS value_text,
       CASE WHEN p.conflict = 1 THEN NULL ELSE p.value_num  END AS value_num,
       CASE WHEN p.conflict = 1 THEN NULL ELSE p.value_json END AS value_json,
       p.block_id AS source_block_id,           -- NULL = file scope
       p.origin,
       r.depth    AS inheritance_depth,
       p.conflict AS has_conflict
  FROM ranked r JOIN properties p ON p.property_id = r.property_id
 WHERE r.rn = 1;

-- The four combining modes (5.1, D103). Only scopes that hold the key contribute, and a scope with a duplicate-key
-- conflict contributes nothing (a diagnostic is reported instead). A target with no contributing scope has no row.
-- List results are compared as sets: the order of items is not significant.
--   union      every item found in any contributing scope
--   intersect  items found in every contributing scope (a contributing empty list empties the result)
CREATE VIEW effective_list_properties AS
WITH scopes AS (
  SELECT c.target_id, c.key, f.merge_mode, COUNT(*) AS n, MIN(c.depth) AS inheritance_depth
    FROM property_candidates c
    JOIN properties p  ON p.property_id = c.property_id
    JOIN blocks b      ON b.block_id = c.target_id
    JOIN field_rules f ON f.file_id = b.file_id AND f.key = c.key AND f.merge_mode IN ('union','intersect')
   WHERE p.conflict = 0 AND p.value_type = 'list'
   GROUP BY c.target_id, c.key
), items AS (
  SELECT c.target_id, c.key, p.property_id, je.value AS item
    FROM property_candidates c
    JOIN properties p ON p.property_id = c.property_id
    JOIN scopes s     ON s.target_id = c.target_id AND s.key = c.key
    CROSS JOIN json_each(p.value_json) AS je
   WHERE p.conflict = 0 AND p.value_type = 'list'
), counted AS (
  SELECT target_id, key, item, COUNT(DISTINCT property_id) AS in_scopes
    FROM items GROUP BY target_id, key, item
)
SELECT s.target_id, s.key, s.merge_mode,
       COALESCE((SELECT json_group_array(k.item) FROM counted k
                  WHERE k.target_id = s.target_id AND k.key = s.key
                    AND (s.merge_mode = 'union' OR k.in_scopes = s.n)), '[]') AS value_json,
       s.inheritance_depth                       -- nearest contributing scope; a combined value has no single source
  FROM scopes s;

--   min / max  the smallest or largest value among contributing scopes whose stored type equals the field's declared type
--              (number, date, or datetime). Dates compare as text, so this reference ASSUMES the extractor stores date and
--              datetime values as ISO 8601 text with datetimes in UTC, which sorts chronologically (D103).
CREATE VIEW effective_extreme_properties AS
SELECT c.target_id, c.key, f.merge_mode, f.value_type,
       CASE f.merge_mode WHEN 'min' THEN MIN(p.value_num)  ELSE MAX(p.value_num)  END AS value_num,
       CASE f.merge_mode WHEN 'min' THEN MIN(p.value_text) ELSE MAX(p.value_text) END AS value_text,
       MIN(c.depth) AS inheritance_depth
  FROM property_candidates c
  JOIN properties p  ON p.property_id = c.property_id
  JOIN blocks b      ON b.block_id = c.target_id
  JOIN field_rules f ON f.file_id = b.file_id AND f.key = c.key
                    AND f.merge_mode IN ('min','max') AND f.value_type IN ('number','date','datetime')
 WHERE p.conflict = 0 AND p.value_type = f.value_type
 GROUP BY c.target_id, c.key, f.merge_mode, f.value_type;

CREATE TABLE tasks (
  block_id     TEXT PRIMARY KEY REFERENCES blocks(block_id) ON DELETE CASCADE,
  status_char  TEXT NOT NULL,
  done         INTEGER NOT NULL CHECK (done   IN (0,1)),
  counts       INTEGER NOT NULL DEFAULT 1 CHECK (counts IN (0,1)),   -- 0 = excluded from the denominator
  CHECK (counts = 1 OR done = 0)
);

-- Tasks in a block's subtree (the block itself included).
CREATE VIEW block_task_rollup AS
SELECT a.ancestor_id AS block_id,
       SUM(t.counts) AS task_count,
       SUM(t.done)   AS completed_task_count,
       CASE WHEN SUM(t.counts) = 0 THEN NULL
            ELSE 1.0 * SUM(t.done) / SUM(t.counts) END AS task_progress
  FROM block_ancestry a JOIN tasks t ON t.block_id = a.block_id
 GROUP BY a.ancestor_id;

-- All tasks in a note.
CREATE VIEW file_task_rollup AS
SELECT b.file_id,
       SUM(t.counts) AS task_count,
       SUM(t.done)   AS completed_task_count,
       CASE WHEN SUM(t.counts) = 0 THEN NULL
            ELSE 1.0 * SUM(t.done) / SUM(t.counts) END AS task_progress
  FROM tasks t JOIN blocks b ON b.block_id = t.block_id
 GROUP BY b.file_id;

CREATE TABLE links (
  link_id         INTEGER PRIMARY KEY,
  source_file_id  INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  source_block_id TEXT REFERENCES blocks(block_id) ON DELETE CASCADE,
  target_file_id  INTEGER REFERENCES files(file_id) ON DELETE SET NULL,   -- NULL = unresolved
  target_block_id TEXT,
  target_text     TEXT NOT NULL,
  kind            TEXT NOT NULL CHECK (kind IN ('prose','embed','relation')),
  property_key    TEXT                                                     -- relation edges only
);
CREATE INDEX links_target ON links(target_file_id, kind);

-- backlink_count: unique OTHER notes with prose links or embeds. in_degree: incoming typed relation edges.
CREATE VIEW note_link_metrics AS
SELECT f.file_id,
       (SELECT COUNT(DISTINCT l.source_file_id) FROM links l
         WHERE l.target_file_id = f.file_id AND l.kind IN ('prose','embed')
           AND l.source_file_id <> f.file_id) AS backlink_count,
       (SELECT COUNT(*) FROM links l
         WHERE l.target_file_id = f.file_id AND l.kind = 'relation') AS in_degree
  FROM files f;

-- Predicate declarations resolved by Rust from predicates.json (6.1). Only what edges and closure need; acyclic, cardinality,
-- domain, range, and inherits produce diagnostics and are checked elsewhere.
CREATE TABLE predicates (
  predicate_key TEXT PRIMARY KEY,
  inverse_key   TEXT,
  symmetric     INTEGER NOT NULL DEFAULT 0 CHECK (symmetric IN (0,1)),
  transitive    INTEGER NOT NULL DEFAULT 0 CHECK (transitive IN (0,1)),
  max_depth     INTEGER NOT NULL DEFAULT 12 CHECK (max_depth BETWEEN 1 AND 32)
) WITHOUT ROWID;

-- Resolved relation edges between notes, per predicate: the authored edge, plus the virtual inverse and symmetric rows (6.1).
-- A link property with no predicate entry is a plain relation and gets its authored edge only. Promoted edges (D39) are NOT in
-- this view: they join it as one more UNION branch when their oracle exists (D104, playbook 3.4).
CREATE VIEW relation_edges AS
SELECT l.source_file_id AS from_file_id, l.target_file_id AS to_file_id, l.property_key AS predicate_key, 'authored' AS origin
  FROM links l WHERE l.kind = 'relation' AND l.target_file_id IS NOT NULL
UNION
SELECT l.target_file_id, l.source_file_id, p.inverse_key, 'inverse'
  FROM links l JOIN predicates p ON p.predicate_key = l.property_key
 WHERE l.kind = 'relation' AND l.target_file_id IS NOT NULL AND p.inverse_key IS NOT NULL
UNION
SELECT l.target_file_id, l.source_file_id, l.property_key, 'symmetric'
  FROM links l JOIN predicates p ON p.predicate_key = l.property_key
 WHERE l.kind = 'relation' AND l.target_file_id IS NOT NULL AND p.symmetric = 1;

-- Transitive closure of each predicate declared transitive, bounded by its max_depth (default 12, cap 32). depth = fewest hops.
-- A note reachable from itself appears with from_file_id = to_file_id, which is how a cycle shows. If plans degrade at vault
-- scale, the indexer maintains the same rows in a closure table with the same name and columns (D42).
CREATE VIEW relation_closure AS
WITH RECURSIVE walk(predicate_key, from_file_id, to_file_id, depth) AS (
  SELECT e.predicate_key, e.from_file_id, e.to_file_id, 1
    FROM relation_edges e JOIN predicates p ON p.predicate_key = e.predicate_key AND p.transitive = 1
  UNION
  SELECT w.predicate_key, w.from_file_id, e.to_file_id, w.depth + 1
    FROM walk w
    JOIN predicates p     ON p.predicate_key = w.predicate_key
    JOIN relation_edges e ON e.predicate_key = w.predicate_key AND e.from_file_id = w.to_file_id
   WHERE w.depth < p.max_depth
)
SELECT predicate_key, from_file_id, to_file_id, MIN(depth) AS depth
  FROM walk GROUP BY predicate_key, from_file_id, to_file_id;

-- relational_children(p) and incoming(p) are this query with the predicate key as a BOUND PARAMETER, never a constant (D25, D55):
--   SELECT to_file_id AS parent_file_id, from_file_id AS child_file_id FROM relation_edges WHERE predicate_key = :p;
-- There is no view with a key written into it, so no test can depend on a particular predicate name (D104).
```

## Appendix B — Examples

### Typed schema (`.notes-app/schemas/item.schema.json`)

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "item",
  "x-notes": { "match": [ { "property": "type", "equals": "item" }, { "folder": "Items/**" } ] },
  "type": "object",
  "required": ["status"],
  "properties": {
    "status": {
      "enum": ["new", "active", "done"],
      "x-notes": { "storage": "markdown" }
    },
    "rating": {
      "type": "integer", "minimum": 1, "maximum": 5,
      "x-notes": { "widget": "rating" }
    },
    "owner": {
      "type": "array",
      "items": { "type": "string", "x-notes": { "kind": "link" } },
      "x-notes": { "prompt": true }
    },
    "started": { "type": "string", "format": "date" },
    "tags": { "type": "array", "items": { "type": "string" }, "x-notes": { "merge": "union" } },
    "progress": { "type": "number", "x-notes": { "storage": "app" } },
    "subtask_progress": { "x-notes": { "formula": "task_progress" } }
  }
}
```

### Visual rules (`.notes-app/rules/10-status.toml`)

```toml
[[rule]]
id = "overdue"
when = 'property("due") < today() and property("status") != "done"'
set = { "data-overdue" = "true" }
targets = ["block", "card", "graph-node"]

[[rule]]
id = "level-high"
when = 'property("level") == "high"'
set = { "data-level" = "high" }

[[rule]]
id = "hub"
when = 'in_degree > 15'
set = { "data-hub" = "true" }
targets = ["graph-node"]

[[rule]]
id = "stale"
when = 'days_between(property("updated"), today()) > 90'
set = { "data-stale" = "true" }

[[morph]]
id = "group-columns"
when = 'property("layout") == "columns"'
morph = "columns"
```

`layout` here is the example's own property key (D114). The app gives no key a meaning, so another vault can match on any property, tag, or expression.

### Theme tokens (`.notes-app/themes/theme-a.tokens.json`, DTCG 2025.10)

```json
{
  "$schema": "https://www.designtokens.org/schemas/2025.10/format.json",
  "surface": {
    "base": {
      "$type": "color",
      "$value": { "colorSpace": "oklch", "components": [0.16, 0.01, 255], "alpha": 1 }
    },
    "sidebar": {
      "$type": "color",
      "$description": "Translucent where native materials are available; opaque fallback applies otherwise.",
      "$value": { "colorSpace": "oklch", "components": [0.18, 0.01, 255], "alpha": 0.75 }
    }
  },
  "text": {
    "primary": {
      "$type": "color",
      "$value": { "colorSpace": "oklch", "components": [0.94, 0.01, 255], "alpha": 1 }
    }
  },
  "accent": {
    "base": {
      "$type": "color",
      "$value": { "colorSpace": "oklch", "components": [0.78, 0.15, 150], "alpha": 1 }
    }
  }
}
```

### Theme bindings (`.notes-app/themes/bindings.json`, D113)

```json
{
  "bindings": [
    { "match": { "folder": "Area A/**" }, "theme": "theme-a" },
    { "match": { "property": "look", "equals": "dense" }, "theme": "theme-b" }
  ],
  "default": "theme-c"
}
```

### Predicates, views, layouts, keymap, and task statuses (examples)

`.notes-app/predicates.json`

```json
{
  "based_on": { "inverse": "basis_for", "transitive": true, "max_depth": 12, "acyclic": true, "inherits": true, "range": ["item"] },
  "member_of": { "inverse": "members", "transitive": true, "acyclic": true },
  "related": { "symmetric": true },
  "contains": {
    "inverse": "contained_in", "transitive": true, "acyclic": true, "range": ["item"],
    "promote": [ { "where": "property(\"role\") == \"summary\"" }, { "heading": "Contents" } ]
  },
  "parent":  { "inverse": "children", "cardinality": "one" }
}
```

`.notes-app/views/board-by-status.json`

```json
{
  "id": "board-by-status",
  "name": "Board by status",
  "kind": "board",
  "source": { "schema": "item", "where": "property(\"status\") != \"done\"" },
  "fields": ["due", "owner", "progress"],
  "group_by": "status",
  "sort": [{ "field": "due", "dir": "asc" }],
  "rules": ["10-status"],
  "on_drop": { "set": "status" }
}
```

`.notes-app/views/contents-tree.json`

```json
{
  "id": "contents-tree",
  "name": "Contents tree",
  "kind": "tree",
  "source": "focus",
  "tree": { "predicate": "contains", "direction": "down", "depth": 6 },
  "fields": ["group"]
}
```

`.notes-app/layouts/main.json`

```json
{
  "format": 1,
  "id": "main",
  "name": "Main",
  "root": {
    "id": "root",
    "type": "split",
    "direction": "row",
    "children": [
      { "id": "left", "type": "tabs", "weight": 2, "panels": [
        { "id": "notes", "name": "Notes", "kind": "list", "source": { "folder": "/" }, "scope": "whole_vault" }
      ] },
      { "id": "center", "type": "tabs", "weight": 6, "panels": [
        { "id": "editor", "name": "Editor", "kind": "note", "source": "focus", "scope": "follows_focus" }
      ] },
      { "id": "right", "type": "tabs", "weight": 2, "panels": [
        { "id": "props", "name": "Properties", "kind": "record", "source": "focus", "scope": "follows_focus" },
        { "id": "links-in", "name": "Links in", "kind": "list", "source": { "links_to": "focus" }, "scope": "follows_focus" }
      ] }
    ]
  }
}
```

`.notes-app/layouts/workbench.json` (the same window with docks)

```json
{
  "format": 1,
  "id": "workbench",
  "name": "Workbench",
  "docks": [
    { "id": "dock-left", "side": "left", "size": 0.2, "strip": "always",
      "root": { "id": "left-tabs", "type": "tabs", "panels": [
        { "id": "notes", "name": "Notes", "kind": "list", "source": { "folder": "/" }, "scope": "whole_vault", "icon": "list" },
        { "id": "links-in", "name": "Links in", "kind": "list", "source": { "links_to": "focus" }, "scope": "follows_focus", "icon": "link" }
      ] } },
    { "id": "dock-right", "side": "right", "size": 0.22,
      "root": { "id": "right-tabs", "type": "tabs", "panels": [
        { "id": "props", "name": "Properties", "kind": "record", "source": "focus", "scope": "follows_focus", "icon": "sliders" }
      ] } },
    { "id": "dock-bottom", "side": "bottom", "size": 0.25,
      "root": { "id": "bottom-tabs", "type": "tabs", "panels": [
        { "id": "problems", "name": "Problems", "kind": "view", "source": { "view": "problems" }, "scope": "whole_vault", "icon": "alert", "badge": { "view": "problems" } }
      ] } }
  ],
  "root": { "id": "center", "type": "tabs", "panels": [
    { "id": "editor", "name": "Editor", "kind": "note", "source": "focus", "scope": "follows_focus" }
  ] }
}
```

`.notes-app/keymap.json`

```json
[
  { "key": "Mod-p", "command": "palette.open" },
  { "key": "Mod-Enter", "command": "task.toggle", "when": "editor" },
  { "key": "Mod-Alt-l", "command": "layout.edit" }
]
```

`.notes-app/tasks.json` (D15, D53)

```json
[
  { "char": " ", "label": "Open",        "counts": "open" },
  { "char": "/", "label": "In progress", "counts": "open" },
  { "char": "x", "label": "Done",        "counts": "complete" },
  { "char": "-", "label": "Dropped",     "counts": "excluded" }
]
```

With this file, `- [ ]` and `- [/]` are open tasks, `- [x]` is complete, and `- [-]` is left out of the denominator, so a block with one of each reports `task_count` 3, `completed_task_count` 1, and `task_progress` 1/3. A task written `- [?]` is not declared, so it counts as open and raises an info diagnostic. With no file, the code fallback treats `x` and `X` as complete and everything else as open.

### Shapes, transitions, constructor, migration, and context (examples)

`.notes-app/schemas/entry.schema.json`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "entry",
  "x-notes": {
    "match": [ { "property": "type", "equals": "entry" } ],
    "extends": ["item"],
    "shapes": [
      { "requires_if": { "when": "property(\"status\") == \"active\"", "require": ["owner", "group"] } },
      { "mutually_exclusive": ["option_a", "option_b"] },
      { "disjoint_with": ["other"] }
    ],
    "transitions": {
      "field": "status",
      "edges": [
        { "from": "new", "to": "active", "guard": "backlink_count >= 2 and diagnostic_count == 0" },
        { "from": "active", "to": "done", "require_input": ["next_entry"] }
      ]
    },
    "constructor": {
      "path": "Entries/{{slug}}.md",
      "properties": { "type": "entry", "status": "new" },
      "body": "## Summary\n\n## Details\n"
    }
  },
  "type": "object",
  "properties": {
    "status": { "enum": ["new", "active", "done"], "default": "new" }
  }
}
```

`.notes-app/migrations/rename-tied-to.json`

```json
{
  "id": "rename-tied-to",
  "steps": [
    { "rename_predicate": { "from": "tied_to", "to": "linked_with" } },
    { "remap_value": { "field": "status", "map": { "wip": "new" } } },
    { "split_slot": { "field": "owner_text", "into": "owner", "as": "links", "separator": "," } },
    { "change_storage": { "field": "score", "from": "frontmatter", "to": "app" } }
  ]
}
```

`.notes-app/contexts/neighborhood.json`

```json
{
  "id": "neighborhood",
  "start": { "arg": "note" },
  "hops": [
    { "predicate": "based_on", "direction": "up", "depth": 2 },
    { "predicate": "member_of", "direction": "down", "depth": 1 },
    { "predicate": "linked_with", "direction": "any", "depth": 1 }
  ],
  "include": { "fields": ["summary"], "blocks": ["heading:Summary"] },
  "max_chars": 12000,
  "format": "markdown"
}
```

## Appendix C — Traceability

**Feature list**

| Feature | Where |
|---|---|
| 1 Surgical editor decorations | 7.5 |
| 2 Editable live mirrors | 7.3 |
| 3 Persistent block IDs; live slices that mutate source and stream to panes | 4.5, 7.2, 7.3 (D1) |
| 4 Automatic link healing | 5.7 |
| 5 Command palette, `[[` and `/` popovers, previews, drag ghosts | W1 |
| 6 Declarative widget containers | W4 |
| 7 `:root` semantic tokens | W2a |
| 8 Recursive split containers | W1 |
| 9 Virtualized explorer and backlink tree | W1 (D5) |
| 10 Editable transclusion widgets | 7.3 (D4) |
| 11 Declarative extension slots | W4 |
| 12 DTCG/OKLCH themes | W2b |
| 13 `@layer` stacks and `@scope` panes | W2a, W2b |
| 14 Native shell: translucency, accent, window controls | W2b |
| 15 Semantic styling and block morphing | W3 |
| 16 View transitions, anchor positioning | W1 |
| Metadata 1 Hierarchical inheritance | 5.1 |
| Metadata 2 Typed schemas and presets | 5.2, 5.3, Appendix B |
| Metadata 3 Computed and rollup fields | 6 (D3) |
| Metadata 4 Bidirectional relation mirrors | 6 |
| Metadata 5 Lossless round-trip editing | 5.5 |
| Unified file/heading/block/inline extraction | 5.1, Appendix A |
| Byte-span surgical patching | 5.5 |
| JSON Schemas enforced in Rust during indexing | 5.2 |
| Recursive CTE inheritance | Appendix A |
| Virtual views and compiled formulas | 6, Appendix A |

**Carried over from earlier drafts**

| Item | Where |
|---|---|
| Import/export safety, BLAKE3, symlinks, no-overwrite, `.obsidian` | 4.6, 10 |
| Theme studio, variable fonts, OS accent and titlebar | W2b |
| Whiteboard panes and floating canvas editor, binary IPC | W6 |
| Number and list controls; inherited source and depth | 5.3 |
| Live-query row deltas; generated bindings | 6, 9, 10 |
| Explicit watch paths | 4.7 |
| Typed CLI queries | W5 |
| UI and platform tests | 10 |

**Review findings addressed**

| Finding | Where |
|---|---|
| Slice-split rejection vs. Rust-authoritative ranges | 7.2, 7.3, D16 |
| Cycle key false positives | 6 |
| Inline-span scope contradiction | 5.1, D11 |
| Schema precedence change and silent ties | 5.2, D10 |
| Duplicate keys: fall-through or block | 5.1, D12 |
| Make portable collisions and placement | 5.6 |
| Catalog lifecycle, retirement, gaps, restore | 4.2, 4.4 |
| Schema version storage | 5.2 |
| Tasks undefined | 5.1, D15 |
| 10,000-row budget semantics | 6, D14 |
| Line endings, BOM, invalid UTF-8 | 5.4, D13 |
| Milestone 1 patches vs. open editor | 5.5, D22 |
| CSS custom-property inheritance; CodeMirror unlayered styles | W2a, W2b |
| Yrs overwrite, compaction, patch path, identity | W7 |
| CLI read locking and bulk atomicity | W5 |
| Undefined terms | Appendix D |

**Declarative definitions**

| Item | Where |
|---|---|
| Nothing hardcoded by name; files declare types, relations, views, layouts | 2 (10), D25 |
| Predicates: inverse, symmetric, transitive, cardinality, domain and range | 6.1, D26 |
| Dual-axis inheritance, `!unset`, merge strategies | 5.1, D27, D28 |
| Derivation rules | 6.2, D29 |
| Saved views, drag write-backs, embedded views | 6.3, D30 |
| Declared layouts, panels, and key bindings | W1, D31 |
| Schema `extends`, storage placement, promote and demote, write policies | 5.1, 5.2, D32 |
| Shapes, seed defaults, transition guards | 5.2, D33, D34 |
| Migrations | 5.8, W5, D35 |
| Constructors | 5.9, D37 |
| Scoped link disambiguation | 6.4, D36 |
| Link promotion from declared scopes | 6.1, D39 |
| Context slices and optional MCP | W5, D38 |

**Earlier decisions not listed above**

| Decision | Where |
|---|---|
| D2 No `.vault/` directory | 2 |
| D6 Live Preview reveals markers per line | 7.5 |
| D7 Mirror mounting | 7.3 |
| D8 No named workspace modes | W1 |
| D9 Structural morphing as a spike | W3 |
| D15 Task defaults (statuses declared by D53) | 5.1 |
| D17 Nested transclusion uses the target's theme | W2 |
| D18 Headings carry no authored anchors | 4.5, 5.6 |
| D19 External moves are suggested, not healed | 4.5 |
| D20 Self-links and `backlink_count` | 6 |
| D21 Grammar additions (`min`, `today()`, `days_between`) | 6 |
| D23, D102 CodeMirror styled by custom properties; where each part is confirmed | 7.1, 7.5, W2a, W2b |
| D24 Theme contrast check | W2 |

**Later decisions (D40 onward)**

| Decision | Where |
|---|---|
| D40, D51 NDJSON segments, spike ledger, conflict copies | 4.2, 4.7 |
| D41 No automatic line-ending change, no collaboration state in Markdown | 5.4, W7 |
| D42, D58 Cache tables, FTS5, refresh cost | 6 |
| D43 Tiering and level of detail | 5.3, W1, W6 |
| D44 Debounced `LiveDoc` | 7.2 |
| D45, D50 SQLite floor, sync-root detection | 3 |
| D46 YAML writer corpus | 5.5 |
| D47, D65 Evicted files, network drives | 4.7 |
| D48 Translucency | W2b |
| D49 Plugin limits | W4 |
| D52, D53, D62 Scope and placement, tasks, promote and demote | 5.1, Appendix B (D53) |
| D54, D60 Second axis deferred, `nearest` | 5.1, 6 |
| D55, D64, D74 Names, rule errors, shape conditions | 6, 6.2 |
| D56, D63 `on_connect`, replace | 6.3 |
| D57 Alias links | 6.4 |
| D59 Match selectors | 5.2 |
| D61, D68 `sync.json`, backup | 3, 4.6 |
| D66, D67, D69, D77 Fallback location, vault ID, read-only index, invalid `vault.json` | 3, 4.1 |
| D70, D71 Placement, `nearest` scope | 5.1, 6 |
| D73, D81 Workbench reference, layout format | W1, Appendix B |
| D75, D76 Build order, test harness | 5.8, 5.9, Appendix A |
| D78, D82, D83 Empty slots, list controls, inspector in the fallback layout | 5.3 |
| D84 Panel kinds and view kinds | W1, 6.3 |
| D86, D87 Docks, layout editor | W1, Appendix B |
| D88, D89 Panel source and scope | W1, Appendix B |
| D90, D91 Tree views | W1, 6.3 |
| D92, D93, D94 Layout limits, weights, initial layout | W1 |
| D95 Transition batches across storage | 5.2 |
| D96 Default fields of in-memory views | 6.3, W1 |
| D97 `modified` intrinsic field | 6.3, Appendix A |
| D98 Undo across stores | 7.6, 4.3, 5.5 |
| D99 View blocks | 6.3, 7.3, 7.5 |
| D100 Per-panel column and sort state, local state keying | 6.3, W1 |
| D101 Agent guides: how the app works, build playbook | 0 |
| D103 Merge modes and their names | 5.1, Appendix A |
| D104, D76 Cache oracles and the fixture rule | 6, Appendix A |
| D105, D106 Focused note, layout write timing | W1 |
| D107 Per-platform results | 0, 7.1 |
| D108 Undo in collaboration mode | 7.6, W7 |
| D109 Materialization quiet period | W7 |
| D110 Content security policy for the WASM split check | 7.3 |
| D111 Measurements without targets | 11 Defaults |
| D112 Keymap file contract | W1, Appendix B |
| D113 Theme bindings | W2, Appendix B |
| D114 Morph bindings | W3, Appendix B |
| D115 Translucency as token defaults | W2 |
| D116 W2b before W4 and W3 | 1 |
| D117 Declared file schemas | 9, 10 |
| D85 Derived against inherited values | 5.1, 6.2 |
| D79, D80 Schema hint, extract block to note | 5.9, 5.7 |

## Appendix D — Glossary

- **Catalog:** per-device, append-only immutable event files under `.notes-app/catalog/`. Source of generated IDs, aliases, app-only property values, and schema versions.
- **Checkpoint:** a device's compacted catalog state (resolved state, conflicts, alias graph, vector clock). Not an index state.
- **Index revision:** the SQLite index state derived from a given set of files and catalog events.
- **Fingerprint:** position-independent identity evidence for a block: note path, normalized heading path, node kind, normalized content hash, occurrence rank. Independent of byte offsets, not of content.
- **Alias:** an immutable edge saying two block IDs refer to one block; resolution uses the transitive closure.
- **Make portable:** a revision-checked write of a deterministic `^anchor` for a block, followed by an alias event.
- **SourceOffsetMap:** the single revision-scoped converter between CodeMirror UTF-16 positions and Rust UTF-8 byte spans.
- **Session:** the canonical per-note editing state: revision, ChangeSet stream, undo history. Views mirror it.
- **Undo step:** one action in a session's undo history, with a text part, an app part, or both. Undoing an app part appends a restoring catalog event and never removes one (D98, 7.6).
- **Mirror:** an editor view bound to a session. A **slice** is a mirror showing one block's range of the target note's document.
- **LiveDoc:** the core's in-memory copy of a session's current text, kept in sync by ChangeSets and reparsed with Comrak.
- **Write token:** a short-lived in-memory record `(path, content hash)` of a file the app just wrote, used to recognize the watcher event as the app's own write.
- **Link-rewrite journal:** a device-local log, outside the vault, of a block move's planned steps and expected revisions, used for crash recovery.
- **Materialization marker:** a content-hash-addressed file recording the Yrs state vector and Markdown hash of a projection.
- **Scope:** the file root or a single block, the unit at which properties are declared and inherited.
- **Property:** a named, typed value owned by one scope, stored in Markdown (front matter, a `key:: value` line, or an inline span) or in the app catalog.
- **Effective value:** the value the resolver reports for a key at a scope, with its source, axis, depth, origin, and diagnostics (5.1).
- **Placement:** the store a value is written to, Markdown (`frontmatter` or `inline`) or `app`. Separate from scope (D52).
- **Axis:** the ordered path the resolver walks to find a value a scope does not hold. `structural` is built. Predicate axes are deferred (D27).
- **Predicate:** a declared link-type property with optional inverse, symmetry, transitivity, cardinality, domain, and range (6.1).
- **Derivation rule:** a declared `when` and `set` pair that adds a read-only virtual property (6.2).
- **View:** a saved spec for a table, list, board, tree, or graph over a set of notes or blocks, with optional write-backs (6.3).
- **Layout:** a declared tree of splits and tab groups holding panels, with optional docks (W1).
- **Dock:** a declared, named container attached to one edge of the window that holds a panel tree and can fold to an icon strip (D86).
- **Layout editor:** the dialog opened by `layout.edit` that edits the active layout as a tree, a form, and JSON, with a live preview (D87).
- **Workspace state:** the device-local half of a window: which layout this device uses, folded docks, active tabs, open notes, zoom, scroll, and window geometry. It never syncs (D67, W1).
- **Panel:** a kind (note, record, list, table, canvas, or view) shown over a source and scope. `list` and `table` are shorthand for in-memory views (D84).
- **Intrinsic field:** a value a note has because it is a file, namely `name`, `path`, and `modified`, used as a view column and written `{ "file": "name" }` (D96). It is not a property, is never stored in the note, and cannot collide with a property key.
- **View block:** a fenced `view` code block in a note that draws a saved view by ID, or an inline spec with only `kind` and `source`, inside Live Preview, transclusions, and hover previews. The Markdown is unchanged (D99, 6.3).
- **Reference note:** the note that a panel's `"focus"` source and a tree view's root resolve against, set by the panel's scope (D89, W1).
- **Placeholder panel:** the panel drawn in place of a layout node the app cannot read or resolve, with a diagnostic, so one bad entry never breaks the window (D81, W1).
- **Match selector:** a declaration inside a schema that says which notes it applies to, by a property the schema names, a tag, or a folder. No property name is built into the app.
- **Sentinel `!unset`:** a value that clears an inherited value in one scope without deleting it from the parent.
- **Shape:** a declared constraint across fields or notes, such as mutual exclusion or disjoint schemas (5.2).
- **Transition:** an allowed change of a field's value, with an optional guard and required inputs (5.2).
- **Seed default:** a lowest-precedence effective value used while a field is unasserted (5.2).
- **Migration:** a declared, dry-run-first bulk refactor of names and values (5.8).
- **Constructor:** a declared recipe for creating a note or block for a schema (5.9).
- **Context slice:** a declared, bounded subgraph compiled into a packet for outside tools (W5).
- **Promoted link:** a prose wikilink inside a declared scope that counts as an edge of a predicate, virtual and read-only, with its origin recorded (6.1).
- **Slice:** the smallest change that is useful, testable, and committable on its own. The unit of work in `docs/build-playbook.md` (D101).
- **Gate:** a point where work stops until stated criteria are met, such as the Stage 4 spike (7.1) or a spike ledger (D51).
