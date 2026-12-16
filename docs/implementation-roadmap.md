# Notes App Implementation Roadmap

This document is self-contained: it holds the staged plan, the decision log, and the full feature list (Live Preview decorations, live mirrors, link healing, themes and native shell, semantic styling, metadata inheritance, typed schemas, declared predicates, views, layouts, shapes, transitions, migrations, and context slices). Terms are defined in Appendix D. Decisions are tagged **(D#)** and collected in section 11.

## 0. How to use this document

This roadmap is a specification. It is complete, and it is dense. Two companion documents turn it into working instructions (D101):

* `docs/how-the-app-works.md` explains the design in plain words, with worked examples. Read it first, once, all the way through.

* `docs/build-playbook.md` gives the order of slices, recipes for common jobs, and what "done" means for each slice.

**Reading order for an agent that starts work.**

1. `AGENTS.md` (rules, ownership, commands).

2. `docs/how-the-app-works.md`, once, all the way through.

3. The next slice in `docs/build-playbook.md`.

4. Only the roadmap sections that slice names, and the decisions they cite.

**Rules for reading this file.**

* Do not read it whole; it is very long. Find a section with `grep -n "^#"` and read a line range. Find a decision with `grep "D<number>"` and read its entry in section 11.

* A **(D#)** tag marks a decision. Section 11 holds its text. Numbers are never reassigned.

* Status words decide what you may build. Text that is *decided* (no qualifier) is built. Text marked *proposed*, *spike-gated*, *deferred*, or *optional*, or that says a spike decides, is **not** built until a decision confirms it. A feature this file does not mention is not built either; ask.

* A result, a pass, or a "done" claim applies to the platform it was measured on (D107). "Done on macOS" is not "done". Where a table has a cell per platform, a cell that was not run is not claimed.

* "Must", "never", and "only" state rules. "Proposal" and "proposed" do not.

* Each stage opens with **In plain words**, **Build order**, and **Done when** lines. They summarize and point. They decide nothing, and if one disagrees with the detailed text below it, the detailed text wins and the summary is the thing to report as wrong.

* This file is read-only for agents. Put questions in the report or an inbox message.

**Where things are.**

| Section | What it holds | Read it when |
| --- | --- | --- |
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

Recommended order (adjustable): Stage 0 → Milestone 1 (Stages 1–2) → Stage 3 in parallel with W2a (tokens and layers) → Stage 4 (spike gate) → W1 → W5 → W2b → W4 → W3 → W6 → W7 (D116). W1's layout reader, fallback layout, pane host, docks, command registry, and palette need only W2a and Stage 2, so they may start before Stage 4. Only panels that need an editor session wait for it. `W2c` (the free-form CSS file and the style maker) and `W1b` (the layout maker) need `W2a`, `W1`, and `W5`, and may run beside the remaining workstreams (D156).

## 2. Architecture invariants

 1. **Markdown** holds portable content, authored `^block-id` anchors, and portable properties (YAML frontmatter and `key:: value`).

 2. **`.notes-app/`** holds the vault identity, schemas, predicates, task statuses, the catalog (immutable events), materialization markers, rules, views, layouts, the keymap, migrations, contexts, themes, extensions, and Yrs logs. There is no `.vault/` directory (D2).

 3. **SQLite** is derived, per user, outside the vault, and deletable. Block IDs are minted in the catalog and projected into the `blocks` table, so deleting or rebuilding the index never changes an ID (D1).

 4. **Parser roles.** Comrak is the only Markdown parser for core and indexing. The same Comrak version and options may also be compiled to WASM for synchronous edit validation in the editor (Stage 4). `@lezer/markdown` is for editor presentation and decorations only; its tree never supplies indexed ranges.

 5. **Rust owns** block IDs, structure, byte ranges, schema validation, formulas, and patching. The renderer never sends SQL or formula text for execution.

 6. **One offset helper.** All UTF-16 ↔ UTF-8 conversion goes through `SourceOffsetMap` at the session/core boundary. No UI or feature module does its own byte or code-unit arithmetic.

 7. **Never silently merge or overwrite.** Stale revisions conflict. A limit breach yields a diagnostic, never a partial result.

 8. **Progressive enhancement.** Native materials, CSS `@scope`, anchor positioning, scoped view transitions, and WebGPU are enhancements. Correctness and readability never depend on them.

 9. **Synced vs device-local.** Synced: vault files, `.notes-app/`. Device-local (per-user app data, never in the vault): device ID and counters, the link-rewrite journal, the SQLite index, the unsaved-draft store, `sync.json` (declared sync roots and conflict-copy patterns, D61), which layout is active, current window geometry, zoom, open tabs, and per-panel column and sort overrides (D100).

10. **Declare, don't hardcode (D25).** No core code refers to a note type, property name, predicate, view, or panel by name. Those come from files in `.notes-app/`. The one exception is a short closed list of Markdown and Obsidian interop keys that those tools define and users do not choose: `tags` and `aliases`. The list grows only by a recorded decision. A second closed list, the intrinsic file fields `name`, `path`, and `modified` (D96, D97), is not a property list at all: those values come from the file itself and are written nowhere. Code supplies only primitives: the value types, the expression grammar, the view kinds, the patch path, and a minimal fallback layout and keymap. Deleting every declared file leaves a working app.

## 3. Stage 0 — Baseline

* **In plain words.** Before adding anything new, prove that the pieces already in the code work, lock that in with tests, and make the SQLite and file-location rules safe. Users see no new feature.

* **Build order.** `docs/build-playbook.md`, slices 0.1 to 0.8: audit, writer thread tests, parallel parsing test, virtualized tree test, SQLite version rule and settings, index and draft location rules, read-only vault, commit the baseline.

* **Done when.** Each existing piece has a characterization test; startup refuses an unsupported SQLite version (D45); the index and drafts refuse a path inside the vault; a vault with no usable local folder opens read-only and stays current; the baseline is committed.

* Audit the uncommitted work and commit a baseline with characterization tests for the writer thread, parallel parsing, the read-only index connection, and the virtualized file tree.

* Record which editor the app ships today. Milestone 1 stays on it (D22).

* **SQLite version and settings (D45).** Bundle a SQLite that contains the WAL-reset corruption fix: 3.51.3, or 3.53.0 and later (3.52.0 was withdrawn). This is a rule on version numbers (D45), not a pin and not one threshold: the startup check accepts 3.51.3 and later 3.51 patch releases and every release from 3.53.0 on, and refuses everything else, which includes every 3.52 release (3.52.0 is the only one, and it was withdrawn) and anything below 3.51.3. Builds take the newest patch of a supported line at build time. The core asserts the linked version at startup and in CI. Connections use WAL, `synchronous = NORMAL`, `foreign_keys = ON`, a `busy_timeout`, and a `journal_size_limit`, and an idle-time `wal_checkpoint(TRUNCATE)` keeps the WAL file from growing under sustained writes. `mmap_size`, `temp_store`, `cache_size`, and `page_size` are set only from Stage 3 benchmark results (slice 3.10), not copied from general tuning guides. The index file, its WAL, and scratch caches never sit inside a vault or any folder a sync client manages; the startup check warns when the resolved index directory is under a known sync root.

* **Every app-owned SQLite file (D50).** The version rule (D45) and the location rule apply to every SQLite file the app creates, not only the index. A store that cannot be rebuilt from vault files (for example durable unsaved-draft storage) differs in three ways: `synchronous = FULL`, it is never removed by "rebuild index", and it has its own backup option. It follows the same rule of staying outside any vault and any sync-managed folder.

* **Finding sync roots is best-effort (D50).** No API lists every sync folder, so the check never claims completeness. It combines: known default locations per OS and the provider config files where they are documented; provider marker files inside a tree (for example `.stfolder`, `.dropbox`); platform placeholder and reparse attributes on the path's ancestors; the filesystem type (network, FUSE); and the sync roots the user declares in the device-local `sync.json` (D61). A hit produces a warning. The actual guarantee is that the index defaults to the OS per-user app-data directory, and the app refuses an index or draft path inside the vault. **Fallbacks (D66).** The default is the OS's local, non-roaming data directory (for example `LocalAppData` on Windows), which network home folders do not redirect. If that location is remote or unwritable, the app offers a folder picker, and a chosen folder is remembered in the device-local `sync.json`. The picker is offered once per session, not on every action. A decline is not stored, because the place that would store it is the one that failed, so the next open offers it again. If no usable folder exists, the vault opens **read-only**: the index is built in memory, the writer thread, the draft store, and every catalog write are off, no device ID is minted, and nothing is written into the vault. A banner explains why and offers the picker. **Read-only vaults stay current (D69).** "No writes" means no durable writes: nothing goes to disk and nothing goes into the vault. The in-memory index is still maintained by the same file watcher and incremental parse pipeline as a normal vault, applied to the in-memory database by a single in-process updater (not the persistent writer thread). On watcher overflow or a dropped event the updater does a full in-memory rescan. The status bar shows "read-only" with the reason, and a manual Refresh action forces a rescan. Editing is disabled in this mode, so there are no app-originated changes to reconcile.

## 4. Milestone 1, Stage 1 — App data, identity, and transfer

* **In plain words.** Give every note and block an identity that survives edits, moves, and syncing between computers. Keep app-only data as an append-only event log that devices write separately and never edit. Make import, export, and backup safe: nothing in the source is changed, and nothing is overwritten.

* **Build order.** `docs/build-playbook.md`, slices 1.1 to 1.11: vault identity, device state, catalog write and read, device lifecycle, fingerprints and IDs, aliases and reconciliation, app-only values, watching and write tokens, checkpoints, transfer, spike ledger.

* **Done when.** The test groups "Transfer and safety" and "Identity and catalog" pass. The source vault is unchanged after an import. Restoring a backup never overwrites a device ID or a sequence number. The spike ledger exists with every cell `not run`, and D40 stays proposed until it is full.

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
    contexts/*.json                     context slice specs (W5, D127)
    extensions/<id>/manifest.json       WASM extensions (W4)
    themes/*.tokens.json, bindings.json theme tokens and theme bindings (W2, D113)

per-user app data (not synced):
  sync.json              device-wide: sync roots, conflict patterns, chosen local folder (D61, D68)
  vaults.json            vault_id to last known paths (hints only)
  vaults/<vault_id>/
    index.sqlite         derived index
    drafts.sqlite        durable unsaved drafts (not rebuildable)
    device.json          device ID, last_sequence, local_counter
    journal/             link-rewrite journal
    extensions-enabled.json  ids of extensions the user enabled on this device (W4, D128)
    dismissed-reviews.json   identity reviews the person dismissed on this device (D140)
    workspace-state.json active layout, open tabs, window geometry, zoom, per-panel column and sort overrides
```

* **Vault identity (D67).** `.notes-app/vault.json` holds `{ "vault_id": "<random id>" }`, minted on first open and synced with the vault. Per-vault device-local stores live under `<app-data>/vaults/<vault_id>/`: the index, the draft store, the device ID and its counters, and the link-rewrite journal. The path is kept only as a hint, so a moved vault reuses all of them. `sync.json` is device-wide and not keyed by vault. A new vault ID means a new device ID, so restore detection (4.2) works per vault. If one device registers two vault paths with the same ID, the app asks whether the second is a copy; a copy gets a new ID. The ID is not a secret and grants nothing. **Invalid or unwritable file (D77).** `vault.json` is the only source of the ID. A missing file in a writable vault is created. A file that is present but invalid, or that cannot be written, refuses a writable open: the vault opens read-only (D66, D69) under an in-memory ID that is never stored, with a banner naming the cause. There is no path-keyed store and no ID derived from the path. The invalid file is never overwritten silently. The banner offers "Back up and recreate", which copies the bad file aside and writes a new `vault.json` with a new ID. Drafts and per-vault state stored under the old ID do not reattach, and the dialog says so. That action is the one explicit, user-requested write a read-only session may make, and the vault can be reopened writable after it.

### 4.2 Catalog events

* A device appends events as one JSON line each to **per-device NDJSON segment files** (D40) when nothing marks the vault as sync-managed. Inside a detected or declared sync folder it writes one immutable file per event until that provider passes the spike ledger below, and readers accept both layouts in one sequence. A line is `{format_version, device_id, sequence, lamport, kind, entity, payload, line_hash}`, where `line_hash` is the BLAKE3 of the other fields. Kinds: `device.register`, `device.retire`, `device.ack`, `identity.mint`, `identity.transition`, `alias.add`, `property.set`, `property.resolve`, `schema.version`, `schema.resolve`, `migration.apply`.

* **Segments.** Only the owning device writes its segments. A segment is named `<first-seq>.ndjson` and rolls over at 500 events or 1 MiB. A segment is closed once the same device has a later segment or a checkpoint covers it, and closed segments are never modified. A reader treats a last line with no newline, invalid JSON, or a wrong `line_hash` as not yet synced: it stops at that point, shows "sync incomplete", and retries. It never repairs or skips the line.

* **Why segments.** Thousands of tiny files per migration or bulk edit stress file watchers and sync providers. Segments cut the file count by about two orders of magnitude and keep the single-writer rule, so providers have nothing to merge.

* **Spike gate.** Append-to-a-file is the pattern some providers handle worst (partial uploads, conflict copies, whole-file re-upload). Before this ships, a spike runs append, rollover, and interrupted-sync cases against iCloud Drive, Dropbox, OneDrive, Google Drive, and Syncthing. If a provider fails, that segment layout falls back to one immutable file per event (the previous layout), which the reader still accepts. The matrix also covers iCloud under load with dataless eviction (stalled uploads, refused deletes, numbered duplicates). No public benchmark of small-file sync latency across these providers was found, so the spike produces the numbers. **Results ledger (D51).** Results go in `docs/spikes/catalog-sync.md` as a matrix of provider (iCloud Drive, Dropbox, OneDrive, Google Drive, Syncthing) by OS by scenario (append, rollover, interrupted sync, second-device convergence, eviction, conflict naming), each cell `not run`, `pass`, or `fail` with the fallback used. Until every provider has a row, D40 stays proposed, writers keep one file per event, and Stage 1 does not depend on the outcome. A provider with no result is unsupported for segments.

* The device ID and counters live outside the synced vault. Local event creation is serialized with the counter lock (D151), never with the index writer lock.

* Readers apply only the contiguous sequence prefix of each device. A gap shows "sync incomplete" and is retried; later events are held back, never applied out of order.

* **Restore detection.** If the catalog holds events from this device ID with a sequence above the local `last_sequence`, the device was restored from a backup. It registers under a new device ID and retires the old one, so sequence numbers and `(device_id, counter)` IDs are never reused.

### 4.3 App-only property values

* App-only property values are catalog events.

* A save carries an `app_revision`: the set of head event IDs for that `(entity_id, key)` pair, not a vault-global value. A `property.set` payload is `{ "key", "value", "value_type", "heads": [...] }` for a value write, or `{ "key", "unset": true, "heads": [...] }` to write the `!unset` sentinel (no value at this scope, and inheritance stops there, D28), or `{ "key", "remove": true, "heads": [...] }` to delete the stored value so the scope has no app entry and inheritance resumes (D147). Setting `null` remains an ordinary empty value per D28. A mismatch against current heads returns a conflict.

* Concurrent heads are all preserved. The current value is the head with the greatest `(lamport, device_id)`. The conflict stays visible until a `property.resolve` event cites every competing head.

* Undo never deletes an event. Undoing an app value appends a new event that restores the earlier value, checked against the heads the original edit wrote (7.6, D98).

### 4.4 Checkpoints, pruning, and device lifecycle

* Each device checkpoints its catalog after **1,000 events or 16 MiB**, whichever comes first. One save emits one batched `identity.transition` event, so identity churn does not inflate the count.

* A checkpoint holds the resolved state, unresolved conflicts (including their head IDs, so resolutions can still cite pruned heads), the alias graph, and a vector clock. Checkpoints are ordered by vector-clock dominance, never wall time. Incomparable checkpoints are both kept and merged by the loader, with block locations recomputed by replay (D139). A checkpoint lists the retirements it applied (D138).

* A returning device loads the newest checkpoint before publishing new events.

* Covered event files are pruned only after every registered, non-retired device has published `device.ack` for that checkpoint, and only when that checkpoint dominates every other known checkpoint and lists every retirement the vault records (D138, D139).

* **Retirement (D119).** Any device can retire another after confirmation. Retired devices no longer block pruning. A retired device that returns registers under a new ID, loads the newest checkpoint, and writes its unpublished events to a local conflict report instead of publishing them—except that any unpublished `identity.mint` and `alias.add` events referenced by authored `^anchor`s in its synced Markdown files are re-emitted as a reconciliation batch under its new device ID (and aliased to any existing ID if the block was already indexed elsewhere), so synced Markdown anchors never lose their catalog history.

### 4.5 Block identity

* Generated IDs are `(device_id, local_counter)`, unique across devices. They are internal and never written to Markdown (D4).

* Each ID carries a **position-independent fingerprint**: vault-relative note path, normalized heading path, Comrak node kind, normalized content hash, and occurrence rank among identical fingerprints. Text is normalized to LF line endings and NFC. Authored block anchors are excluded.

* App edits and moves preserve IDs with explicit `identity.transition` events.

* **Aliasing.** Two IDs are aliased only when their fingerprints match and identify one block in each relevant index revision, or when an identity-transition event proves the relationship. If several candidates remain, keep the IDs separate and report ambiguity. Alias edges are immutable; resolution uses their transitive closure. References are never rewritten once and forgotten.

* **External edits** cannot emit transitions. Reconciliation matches by exact fingerprint. On failure the old ID is reported as orphaned with a candidate list, and a user-confirmed relink emits a transition. The app never guesses.

* **External moves** between notes are detected as probable moves (an authored anchor or content hash gone from note A and present exactly once in note B) and offered for confirmation. They are not healed automatically (D19).

* Headings carry no authored anchors. In Markdown they are addressed by heading path; the app addresses them by generated ID (D18).

### 4.6 Transfer

* **Import.** The source vault is opened read-only and never modified. Every copied file is verified with BLAKE3 against the source. Unknown files and `.obsidian` are preserved byte-for-byte. Hidden files outside `.obsidian` are copied but not indexed. Symlinks are never followed and are recorded as skipped. A name collision never overwrites: the new file gets a suffix such as ` (imported 2)`. The final report lists copied, skipped (with reason), renamed, and mismatched files.

* **Obsidian export** contains Markdown and authored anchors only. `.notes-app/` is omitted by default.

* **Workspace backup** includes `.notes-app/` with separate options for the data model (schemas, predicates, and task statuses), the catalog, themes and rules, extensions, views, layouts, and keymap, migrations and contexts, and Yrs logs. An optional **unsaved drafts** item, off by default and part of the same backup command (D61), adds a consistent snapshot of the device-local draft store taken with SQLite's online backup API. It is listed in the manifest with the vault ID (D67) and is restored only by an explicit prompt into a vault with that ID. A restored draft whose base revision no longer matches the file on disk becomes a conflict draft shown in the three-way compare (7.6), never applied silently. `sync.json` and the index are never included. It writes a BLAKE3 manifest and verifies the result after writing.

### 4.7 Watching

* Watch these paths explicitly: `.notes-app/schemas`, `predicates.json`, `tasks.json`, `vault.json`, `catalog`, `rules`, `views`, `layouts`, `keymap.json`, `migrations`, `contexts`, `themes`, `extensions`, `materializations`, `yrs`. Keep ignoring all other hidden paths. `.obsidian` is preserved but not indexed.

* The app's own writes are recognized by write tokens (Appendix D) and are not treated as external edits.

* **Evicted and placeholder files (D47).** A file the sync provider has evicted can look normal to `stat` while holding no data (macOS APFS dataless files, and the equivalent recall attributes on Windows). Reading it triggers a network fetch. Before reading, the scanner checks the platform's not-downloaded flag. The first pass is metadata-only. Content reads then hydrate on demand with bounded concurrency, show a visible "downloading" state, and time out into a diagnostic, so opening a large vault never starts thousands of downloads at once. An unavailable file is not empty and not deleted: its index rows and identities are kept, and nothing is written or relinked because of it.

* **Eviction is never deletion (D47).** A path that disappears is treated as a deletion only after the platform confirms it is gone and not merely unavailable. The same rule protects links, aliases, and block IDs.

* **Conflict copies (D51).** Files whose names match a conflict pattern are indexed as ordinary files and flagged as a probable conflict copy of the original. A name match alone never decides: the original must exist beside it and the content must differ. Shipped defaults, each to be confirmed in the spike: Dropbox `name (<user>'s conflicted copy <date>).ext`; Syncthing `name.sync-conflict-<date>-<time>-<device>.ext`; iCloud a numbered duplicate `name 2.ext`; OneDrive `name-<computer>.ext`. Google Drive has no verified rule, so it falls under the generic numbered-duplicate heuristic `name (1).ext`. The patterns are data: the device-local `sync.json` can add or remove entries (D61, D68), and an unknown pattern only reduces detection. The app offers the three-way compare (7.6). It never deletes or merges one automatically.

* **Layered sync engines (D47).** If the vault sits under a known cloud-sync root and also carries another sync tool's marker (for example Syncthing's `.stfolder`), a first-run diagnostic warns that eviction can be propagated as deletion. Two paths that differ only by letter case are reported as a case collision.

* **Other platforms (D51).** Linux has no common placeholder flag. The scanner detects network and FUSE filesystems by type, marks them "possibly remote", and applies the same conservative path: metadata first, bounded concurrency, and a read timeout that becomes an unavailable diagnostic. The spike records per-OS results in the ledger. Mobile platforms are out of scope.

* **Windows network drives (D65).** A path is "possibly remote" when `GetDriveType` reports a remote drive (including mapped drives) or the path is a UNC path (`\\server\share`), or when the recall or cloud-files attributes are set on the file or a parent folder (OneDrive-style placeholders). A hit uses the conservative path above. A vault on a network drive is allowed, with a warning. The index and the draft store are never allowed there, because SQLite WAL needs shared memory on a single host: the app refuses the path and uses the default app-data location. Detection is confirmed per OS in the spike ledger and is not claimed for anything untested.

## 5. Milestone 1, Stage 2 — Metadata and revision-checked editing

* **In plain words.** Read properties out of notes together with the exact bytes they occupy, work out inherited values, check notes against the schemas users write, and let the inspector change a value by replacing only that value's bytes, safely. Block moves and "make portable" belong here too.

* **Build order.** `docs/build-playbook.md`, slices 2.1 to 2.11: extraction, effective values, task statuses, schemas, `SourceOffsetMap` (before any patching), the YAML writer decision, lossless patch, Host API, inspector, storage authority and move value, make portable and block moves. Migrations (5.8) and constructors (5.9) come later in W5 and W1.

* **Done when.** The test groups "Metadata and schema" and "Offsets and patching" pass. A no-op patch leaves the file byte-identical. A stale revision returns a conflict and writes nothing. The inspector, as the `record` panel, edits Markdown-backed and app-backed values. This ends Milestone 1.

### 5.1 Extraction and scopes

* **One typed table.** File, heading, block, and inline-span properties normalize into one `properties` table (Appendix A). Each row records its origin: `frontmatter`, `line` (`key:: value`), `span` (`[key:: value]` or `(key:: value)`), or `catalog` (app-only). Value types: text, number, boolean, date, datetime, link, enum, list. Rows carry the UTF-8 byte span of the value.

* **Scope tree.** The scopes are the file root and the blocks. Headings are blocks that nest by level. Other blocks hang off the nearest heading or parent list item through `parent_id`. YAML belongs to the file root. A property belongs to the block that contains it. A paragraph made only of `key:: value` lines immediately after a heading—with zero blank lines or a single blank line and no intervening block—attaches to that heading (D11, D121).

* **Inline spans are not a scope.** They belong to their containing block and keep their own byte span for patching (D11).

* **Duplicates.** The same key twice in one scope (duplicate YAML keys, repeated line or span keys in one block) produces a diagnostic, marks the rows as conflicts, and yields no effective value. A conflicted scope blocks inheritance rather than falling through to a parent value (D12). YAML plus an inline value for the same key is inheritance, not a duplicate. Separate blocks are separate scopes.

* **Inheritance.** Resolve from the block up its `parent_id` chain to the file root; nearest scope wins. Each field's `merge` strategy decides how values combine: `override` (the default, nearest wins), `union` or `intersect` for lists, `min` or `max` for numbers and dates (D103). A scope with a duplicate-key conflict contributes nothing to a combining mode and carries a diagnostic, and a field with no contributing scope has no value. An `!unset` ends the walk in every mode, so scopes above it contribute nothing. Appendix A defines each mode as a view and reads each field's mode from a derived `field_rules` table. Example: `group:: [[Alpha]]` on a file or heading reaches every nested task in live queries without cluttering each line.

* **Clearing and axes.** A child scope can clear an inherited value with the sentinel `key:: !unset`. In YAML the sentinel is the quoted string `"!unset"`, so Obsidian reads it as plain text. An empty or `null` value stays an ordinary empty value, not a clear (D28). Deferred, not built (D27, D54, and Axes in depth): a schema may set `inherit_from`, an ordered list drawn from `structural` (the default: block up to file root) and the names of predicates marked `inherits: true`, such as `based_on`. After the structural chain, resolution continues through the notes those predicates reach, nearest first, up to the predicate's `max_depth`. Two supertypes giving different values for one key at the same distance is a conflict with no effective value, as in D12 (D27). Effective-property responses name the axis and the source note. Until a decision builds a second axis, `inherit_from` and `inherits` are accepted, ignored, and reported with an info diagnostic, and responses carry `axis: structural` only.

* **Storage authority.** A schema field declares `storage: markdown` or `storage: app`. If the same field is found in both stores, report a conflict instead of shadowing or merging. A field with no schema is Markdown-backed. App-only storage requires a schema declaration. Markdown-backed fields may set `placement: frontmatter` (the default at file scope) or `placement: inline`, a `key:: value` line (the default at block scope). Promote and demote are named shortcuts for the placement-only case of **move value** (below, D62): promote moves an app value into the note, demote moves a note value into the app, both at the same scope. They share one code path with the general action, so they use its journaled steps (write the destination, verify, retire the source) and its revision checks. A value present in both stores is the conflict above (D32). Two placements have no unambiguous Markdown location and are not representable: block-scope `frontmatter` and file-scope `inline`. A field declared with one gets a non-blocking diagnostic on its declaration, writes to that combination are refused, and existing text is never touched (D70).

* **Effective-property responses** include value, type, source (block or file), inheritance depth, origin, and diagnostics.

* **Scope and placement are separate (D52).** Placement says where a value is stored (Markdown or app). Scope says which entity owns it (file root or block). App values are catalog events keyed by `(entity_id, key)`, where the entity is a note or a block ID, so an app value can exist at either scope and takes part in inheritance like a Markdown value, with source `app`. A **move value** action changes scope, placement, or both. It is revision-checked and journaled in two steps: write the destination, verify that the index shows it, then retire the source. It is not atomic across stores. An interrupted run leaves both copies, which is reported as the existing storage-authority conflict, and running it again finishes the move. A move into a scope that already holds the key is rejected. A move value stays inside one note: its source and destination are scopes of the same note, so it belongs to that note's session and history (D98). Moving a value to a scope of another note is not offered in the interface, and a typed request or CLI call for it is rejected with `cross_note_move` and changes nothing. A person who wants the value in two notes sets it on the second note and clears it on the first, which are two edits in two sessions with two histories.

* **Rename and identity (D52).** A note has a catalog entity ID, minted at first index like block IDs, and app values attach to that ID, not the path. An in-app rename or move emits an identity transition, so the values follow. An external rename emits no transition (4.5). The app lists the old path's app values as orphaned, offers the probable new path (same content hash, exactly one match) for confirmation, and relinks only when the user confirms (D19).

* **Tasks** are list items with a `[ ]`-style status character. Statuses are declared in `.notes-app/tasks.json` (D15, D53): a list of `{ "char", "label", "counts" }`, where `counts` is `open`, `complete`, or `excluded` (left out of the denominator, as cancelled-style statuses usually are). When the file is absent, a code fallback applies: `x` or `X` is complete and every other character is open. A character the file does not declare counts as open and raises an info diagnostic. The inspector's task controls and `task_progress` read the same map.

#### Properties in depth

This explains the bullets above in one place. It adds no new rules. Where it states a rule, the cited decision is the source.

* **What a property is.** A property is a named value that belongs to one scope. The roadmap names no property except the interop keys `tags` and `aliases` (D25). Every other key exists because a note, a schema, a predicate, or a rule declares it. A stored property has these parts:

| Part | Meaning |
| --- | --- |
| Key | The name, compared as normalized text. A schema may declare it, but an undeclared key still works as a plain Markdown-backed property. |
| Scope | The entity that owns the value: the file root or one block (D52). |
| Value and type | One of text, number, boolean, date, datetime, link, enum, or list. A schema supplies the declared type, and without one the type is read from the text. |
| Origin | Where the text is written: `frontmatter`, `line` (`key:: value`), `span` (`[key:: value]` or `(key:: value)`), or `catalog` (app-only). |
| Span | The UTF-8 byte range of the value, which patching uses (5.4, 5.5). |
| Diagnostics | Parse, duplicate, storage, type, and shape findings attached to the key. They never block a save. |

* **The four sources of a value.** An effective value can come from one of these, and the response names which one (`source`).

| Source | Where it lives | Writable | Notes |
| --- | --- | --- | --- |
| Authored | Markdown: front matter, a `key:: value` line, or an inline span | Yes | The portable source of truth. |
| App | A catalog event keyed by `(entity_id, key)` | Yes | Only for a field that declares `storage: app`. It takes part in inheritance like a Markdown value (D52). |
| Derived | A derivation rule (source `rule:<id>`) or a schema field that declares `formula` (source `formula`) | No | Virtual, never written to Markdown. An authored or app value for the same key wins (D29, D153). |
| Seed default | A schema field's `default` | No | Lowest precedence, used only while the field is unasserted. Only a constructor writes it into Markdown (D34). |

* **Placement and scope are independent (D52).** Placement is the store, Markdown or app. Scope is the owner, file root or block. The valid combinations are:

|  | File-root scope | Block scope |
| --- | --- | --- |
| `frontmatter` | Yes (default at file scope) | Not representable (D70) |
| `inline` (`key:: value`) | Not representable (D70) | Yes (default at block scope) |
| `app` | Yes | Yes |

A field declared with a non-representable combination gets a non-blocking diagnostic on its declaration, and writes to it are refused. Moving a value between scopes or placements is the journaled **move value** action, not an edit.

* **How one value is found.** For a key at a scope, the resolver follows these steps in order and stops at the first that produces a result.

  1. If the scope holds the key more than once, or holds it in both stores, the result is a conflict with no effective value, and inheritance does not fall through to a parent (D12, D32). In a combining mode that scope is skipped instead and the walk goes on (D103).

  2. If the scope holds exactly one value, that is the value. The sentinel `!unset` yields "no value here" and stops the search (D28).

  3. Otherwise move to the parent scope and repeat. The field's `merge` strategy decides whether a nearer value replaces the farther one (`override`) or combines with it (`union`, `intersect`, `min`, `max`).

  4. Only if the walk ended at the file root with no value, no conflict, and no `!unset`: apply a derived value for the key (a derivation rule or a schema `formula`, D29, D153), then the seed default (D34).

  5. Report the value with its type, source, inheritance depth, origin, and diagnostics.

  Steps 1 to 3 are the structural axis described below, as `override` runs it. A combining mode does not stop at the first value: it walks every scope up to the file root or the first `!unset`, skips a scope that holds a conflict, and combines what is left (D103). Step 4 is not inheritance. An authored value always beats a derived one, including a value inherited from a parent scope, and a derived value beats a seed default (D85). Under `override`, a conflict or an `!unset` ends the search before step 4, and in a combining mode an `!unset` does the same, so neither a derived value nor a default can fill in behind it.

* **What the schema adds.** A schema never creates a property. It describes keys, and the same Markdown is valid without it. Matching (D59) chooses which schemas apply. Per field a schema can set the type and enum, `storage`, `placement`, `merge`, `widget`, a seed `default`, `required`, `prompt` (D78), `formula`, `mirror`, and write policies. Unknown keys on a matched note stay editable as untyped text.

* **Worked example.** A note with neutral names:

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
| --- | --- | --- | --- | --- |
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

* **Where each part is built.** Extraction and the effective-property response are Stage 2, along with typed controls (5.3), patching (5.5), and move value. Shapes, transitions, formulas, derivation rules, and relation edges are Stage 3. Nothing here assumes a particular key or value.

#### Axes in depth

* **What an axis is.** An axis is the path the resolver walks to look for a value when the starting scope does not hold one. An axis has four parts: a starting point, an ordered sequence of places to look, a stop rule, and a rule for combining or conflicting values. Every response carries an `axis` field so a value's origin is always explainable. The field exists now, with the value `structural`, so adding an axis changes no API (D54).

* **The structural axis (built).** It starts at the block and goes up through `parent_id` to the file root.

| Part | Rule |
| --- | --- |
| Starting point | The block the question is asked about, or the file root. |
| Places to look | Each ancestor scope in order: parent list item or heading, outer headings by level, the file root. |
| Stop rule | `override`: the first scope that holds the key, including a conflict or an `!unset`. A combining mode: the file root, or the first `!unset`. |
| Combination | The field's `merge` strategy: `override`, `union`, `intersect`, `min`, or `max`. |
| Conflict | Under `override`, a scope with a duplicate or a two-store value stops the walk with no effective value (D12). A combining mode skips that scope and reports a diagnostic (D103). |
| Limit | Bounded by the depth of the document, with no cycles, because scopes form a tree. |

Because the walk stays inside one note, it needs only that note's rows. It is a query over `properties` and `parent_id`, with no link traversal.

* **A second axis (deferred, D27 and D54).** A schema may set `inherit_from`, an ordered list of axes. The names allowed are `structural` and any predicate declared with `inherits: true`. After the structural walk finds nothing, the resolver continues through the notes that the predicate reaches, nearest first, up to that predicate's `max_depth`.

| Part | Rule |
| --- | --- |
| Starting point | The note, after the structural walk found nothing. |
| Places to look | Notes reached through the predicate's closure, fewest hops first. Only each target note's file-root effective value counts (the same rule as D71). |
| Stop rule | The first distance at which any note holds the key. |
| Combination | The field's `merge` strategy, as for the structural axis. |
| Conflict | Under `override`, two notes at the same distance with different values: no effective value and a diagnostic naming both (D27). A combining mode combines them. |
| Limit | `max_depth`, the closure's cycle check, and the scan limit. |

An example, with `inherit_from: ["structural", "based_on"]`: Alpha has `based_on:: [[Gamma]]` and no `status` anywhere in its own scopes. Gamma has `status:: new` at its file root. Alpha's effective `status` is `new`, with axis `based_on`, source Gamma, and depth 1. This is **not built**. Until a decision builds it, files that set `inherit_from` or `inherits` load, are ignored, and report an info diagnostic, so nothing breaks when it is added.

* **What stands in for it today.** `nearest("<predicate>", "key")` (D60, D71) reads the same kind of value through a predicate and returns it as a read-only formula result. Derivation rules (6.2) can set a virtual property from a condition. Neither changes how the structural walk behaves, and each shows its source.

| Need | Use | Writes to Markdown | Appears as an inherited value in the inspector |
| --- | --- | --- | --- |
| A nested scope shares a value from its heading, list item, or note | Structural axis | Only when the person edits | Yes, with depth |
| A note takes a field from a class-like note it points to | `nearest` in a formula or view field | No | As a computed value |
| A value follows from a condition on other values | Derivation rule | No | In Computed |
| A new note starts with a value already filled in | Seed default, or a constructor property | A constructor does | As a default |
| A parent summarizes its children | A formula over `structural_children` or `relational_children` | No | As a computed value |

* **What is not an axis.** Roll-ups go from children to parent, and axes go from parent to child. Relation mirrors give a note a virtual list of what points at it. Embeds show another note's text, but the values they carry belong to the note that holds the text. Seed defaults are a value source and not a place to look. Saved views and queries read effective values but never decide them.

* **Other axes people ask about (not planned).** The roadmap does not plan a folder axis, a tag axis, a vault-wide default axis, or a per-field choice of axis. Each would need a decision with its own start point, stop rule, and conflict rule, and the `axis` field and the `inherit_from` list are where it would attach. Revisit D27 only when a concrete case remains that derivations and `nearest` cannot cover (D54).

* **If the second axis is built.** Its tests, added to the "Metadata and schema" group in section 10 at that point, are: structural before the predicate, the depth cap, a two-parent conflict at the same distance, and the axis and source named in the response. The same-distance rule and the cycle check must match `nearest` so one note cannot get different answers from the two.

### 5.2 Typed schemas

* Schemas are local JSON Schema documents (Draft 2020-12 subset: `$schema`, `$id`, `title`, `description`, `type`, `enum`, `const`, `default`, `required`, `properties`, `items`, `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `minLength`, `maxLength`, `pattern`, `format` (`date`, `date-time`, `uri`, `email`), and `x-notes`; D122) with `x-notes` annotations. Unsupported JSON Schema keywords (`$ref`, `$defs`, `allOf`, `anyOf`, `oneOf`, `not`, `additionalProperties`, `patternProperties`, `dependentRequired`) are accepted without failing load, ignored during validation and control generation, and reported once as an info diagnostic on the schema file. An example is in Appendix B.

* **Annotation reference.** Where each `x-notes` member lives. The levels come from the sections cited, and where the text is silent they follow the Appendix B examples.

| Member | Level | Meaning |
| --- | --- | --- |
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

* **Matching order (D10):** property selectors first (sorted by property key, then matched value, then schema ID); then tag selectors (sorted by normalized tag, then schema ID); then folder globs (more literal path segments, then fewer wildcards, then schema ID). The selectors are declared by each schema (below), and the app names no property for matching. Distinct fields compose. For a field defined by several schemas, the first match wins and a diagnostic names the others. Required fields union across matches.

* **Match selectors (D59).** `x-notes.match` is a list of selectors, and the schema applies to a note when any one matches. A selector is one of: `{ "property": "<key>", "equals": v }`, with `in` (a list of values), `contains` (a list-valued property holds the value), or `exists` in place of `equals`; `{ "tag": "<tag>" }`, which matches that tag and its nested children, from front matter `tags` and inline `#tags`; `{ "folder": "<glob>" }`; or `{ "all": [selector, ...] }` for AND. Property selectors read the note's file-level properties and compare normalized text (NFC, trimmed, case-sensitive). The schema chooses the property key, so one vault can match on `type`, another on `kind`, and one note can match two schemas that use different keys. A schema with no `match` applies only through `extends`. A note whose property matches no schema is simply untyped. Selectors compile to typed filters, never SQL, and populate a derived schema-match table.

* **Composition.** A schema may declare `extends: [schema-id, ...]`. It takes fields, required lists, annotations, and formulas from the named schemas in order, later ones overriding earlier ones, and its own fields override all. A cycle is rejected with a diagnostic, and two parents that share an ancestor resolve that ancestor once. `extends` is separate from matching (D10): a schema applies to a note because it matches, and brings its parents with it (D59).

* **Write policies.** A field may declare `auto_link` (wrap a bare note name in `[[ ]]`) and `canonicalize_aliases` (replace an alias with the target's canonical name). Policies apply only to text the app is writing at that moment. They never rewrite existing note text.

* **Shapes (D33).** `x-notes.shapes` is an ordered array of single-key constraint objects evaluated in Rust during indexing: `exactly_one_of`, `mutually_exclusive`, `requires_if` (a `when` expression and the fields it then requires), and `disjoint_with` (schema IDs a note may not match at the same time). Graph rules (`acyclic`, `cardinality`) live on predicates (6.1). A violation is a non-blocking diagnostic on the offending field or edge.

* **Seed defaults (D34).** A field's JSON Schema `default` is a seed default: an effective value with source `default` and the lowest precedence, used only while the field is unasserted. `!unset` clears it. The indexer never writes a default into Markdown; only a constructor (5.9) does. Derivations (6.2) are a separate mechanism and are always read-only.

* **Transitions (D33).** `x-notes.transitions` names a field and lists allowed `edges`. An edge may have a `guard` (the expression grammar, plus `diagnostic_count`) and `require_input` (fields to ask for in the same edit). The inspector and CLI disable an edge whose guard is false and show the unmet condition, and collect required inputs into one revision-checked patch. **Batches and storage (D95).** An edge's field and its `require_input` fields are written as one batch only when they all share one storage. Markdown fields go in one revision-checked patch. App fields go in one `property.set` catalog event whose payload carries every key for that entity, checked against each key's `app_revision`, so a stale head rejects the whole batch. An edge whose fields span both stores is disabled, and the inspector says which fields differ in storage. Nothing is written across stores in one step. Transitions guide the user and do not lock the file: an edit made in another tool that breaks the edge table is reported as a diagnostic and never reverted or blocked.

* **Staging.** Shapes and guards use the Stage 3 expression grammar, so they are built in Stage 3 even though they are declared in the schema.

* **Versions.** The working file in `.notes-app/schemas/` is what users edit. Each observed content hash becomes a `schema.version` event with parent hashes, and the content is stored as an immutable blob in `.versions/`. A hand edit on a device creates a version whose parent is that device's last known head.

* **Concurrent heads.** The active schema is the lexicographically smallest content hash among known leaf heads. All branches are preserved, and the conflict and active hash are shown. A resolving version cites every head. If sync leaves the working file different from the active blob, show a diagnostic with "adopt active" and "keep mine" (the latter is a resolution).

* **Validation.** Rust validates during indexing and emits inline diagnostics with source spans. Validation never blocks saves.

### 5.3 Property controls

* Typed inspector controls: enum dropdown, date picker, number (with schema ranges, for example a `minimum` of 1 and a `maximum` of 5), rating, list editor, and a fuzzy note-link selector for `link[]` fields.

* **List and link item controls (D82).** The inspector response carries, for each field, its value type and, for an array, the declared `items` schema subset: `type`, `enum`, `format`, `minimum` and `maximum`, `x-notes.widget`, and `x-notes.kind`. Schema parsing records whether a link field is a scalar (`kind: link` on the field) or a list (`kind: link` on `items`), with cardinality `one` or `many`. The list editor renders one type-aware control per item: an enum dropdown, a number box, a date picker, a toggle for booleans, text for strings, and the fuzzy note selector for link items. Items are written back with their declared type (numbers as numbers, links as `[[...]]`), and items the person did not touch keep their original text (5.5). An `items` schema the editor cannot render (objects, nested arrays, `oneOf`) is shown read-only with an "Edit in source" action. Values are never coerced to text, and there is no raw JSON editor.

* The inspector shows inherited values with their source and depth, plus an "override here" action that writes at the current scope.

* **Tiers (D43).** Direct values (set on this scope) come first with full controls. Inherited and derived values follow in a muted, collapsed-by-default group once there are more than five, each with a source pill (the scope or rule it came from) and the override action. Optional schema fields with no value are not rendered as empty inputs; one "Add property" control lists them. The inspector itself names no property.

* **Empty slots (D78).** The converse also holds. When a schema matches, every field that is in its `required` list (after composition, 5.2) or carries `x-notes.prompt: true` and has no effective value renders at once as an empty slot input in the direct tier, in schema order, with the field's typed control. The slots are one tab sequence, so Tab moves from slot to slot without a pointer, and Enter or leaving a filled slot writes through the normal patch path. So assigning a value that makes a schema match scaffolds the blank slots to fill in. Details:

  * A field that has any effective value (direct, inherited, derived, or a seed default, D34) is not an empty slot. It shows in its usual tier. An inherited or default value can be overridden from there.

  * A slot is interface only. Nothing is written for it, so an empty slot leaves the Markdown unchanged and no placeholder text is stored. Clearing a value returns its slot.

  * A slot appears only at a scope where the field's declared placement is representable (D70). A field declared at another scope shows its slot there.

  * A skipped required slot never blocks a save. It keeps its existing non-blocking diagnostic, and `prompt` adds none. A `prompt` field that is not required is a suggestion and produces no diagnostic.

  * Fields that several schemas define follow the first-match rule (5.2), so one field gives one slot. Computed and formula fields never render as slots.

  * Slots take focus only on explicit request, such as the "Fill in properties" command, so opening a note never moves the cursor out of the editor.

* **Scope breadcrumb.** The inspector header shows the scope chain (file, heading path, block). Selecting a segment moves the inspector to that scope.

* Board status pills and similar controls use the same patch path.

* **Where the inspector lives in Stage 2 (D83).** The inspector is the `record` panel of D31, not a special case. The in-code fallback layout has three panels: the editor, the file tree, and a `record` panel that follows focus. Stage 2 builds the panel renderer and a minimal fixed host for these three kinds, so the inspector ships with Milestone 1 and needs neither W1 nor a temporary host. W1 adds declared layout files, splits, moves, and the other panel kinds, and it reuses the same `record` renderer.

### 5.4 SourceOffsetMap

* One revision-scoped mapping between CodeMirror positions (UTF-16 code units in an LF-normalized document) and Rust source spans (UTF-8 byte offsets). It is built from the exact bytes of the source revision. It rejects offsets that are not character boundaries or that fall inside a CRLF pair.

* A per-line terminator table (LF, CRLF, CR) handles uniform and mixed line endings. Bytes are read left to right: a CR immediately followed by an LF is one CRLF terminator, any other CR is a lone CR terminator, and an LF followed by a CR is two terminators (D137). Edits preserve the terminators of untouched lines. Newly inserted line breaks use the file's dominant ending (LF on a tie). **Normalize line endings to LF** stays available as an explicit, revision-checked action (D13).

* A UTF-8 BOM is recorded: the editor document excludes it, byte spans include it, and saves preserve it. Invalid UTF-8 opens read-only with a diagnostic. The editor may show it with replacement characters, but that text never reaches a patch, a save, an offset map, or the catalog (D137).

* The map is immutable per revision and never edited in place. An edit is translated against the current revision's map, applied to the Rust buffer, and the save or session step returns a new revision with a new map, built off the typing path when it is large. A ChangeSet that spans or inserts line breaks therefore cannot corrupt later offsets.

* Normalizing to LF is never automatic and is not nudged on import or first edit (D13, D41). A file keeps the endings it has until the user runs the explicit action.

* Rust-derived spans plus the Markdown file revision are required for portable property and block patches. App-only changes use their own `app_revision`.

### 5.5 Lossless patching

* Patch kinds: `property.value`, `property.add`, `property.remove`, and `task.toggle` (the status character only).

* A patch replaces only the target value bytes. YAML comments, key order, spacing, blank lines, and unrelated prose are untouched. If the existing formatting cannot be patched safely, reject with an explanation instead of rewriting surrounding text.

* **YAML library (D46).** `serde_yaml` is archived and `yaml-rust` is unmaintained, so neither is used to write front matter. Stage 2 picks a lossless parser, or a small purpose-built span finder, by running a corpus: a no-op patch and a value patch must preserve comments, blank lines, quoting, flow style, key order, anchors and aliases, and custom tags. The candidates (`yaml-edit`, `noyalib`, `oneyaml`, `yamlpath` with `yamlpatch`) are young, and none documents tag handling. The `!unset` sentinel is the quoted string `"!unset"` (D28), so no YAML tag is required, but real vaults contain tags and they must survive.

* A patch names a stable ID and the expected revision; Rust resolves the byte span from the current index. A stale revision surfaces as a conflict.

* In Milestone 1, property controls on a note with unsaved editor text are disabled with a "Save first" hint. They never patch underneath the editor. In Stage 4, inspector edits become session transactions (D22), and app-only values and moves between stores join undo as described in 7.6 (D98).

### 5.6 Make portable

* **Make portable** writes a deterministic anchor and accepts no custom name. The anchor is 8 lowercase base32 characters (`a-z2-7`) derived from BLAKE3 of the block fingerprint. Devices with the same fingerprint produce the same anchor.

* **Collisions.** If the derived anchor already exists on a different block in the note, re-derive with an incrementing collision counter in the hash input until unique.

* **Placement.** For paragraphs, list items, and tasks, append ` ^id` to the block's last line. For quotes, callouts, tables, and code fences, put `^id` on its own line after the block, separated by blank lines. Headings cannot carry anchors (D18).

* **Commit protocol.** The revision-checked Markdown write is the commit point. After it succeeds, append the alias event. If the patch fails its revision check, write no alias.

* **Recovery.** On startup or indexing, recover a missing alias event by recomputing the derived anchor for each known block fingerprint in the note and matching it to an unlinked authored anchor. If the block changed in the meantime, the anchor stays a plain authored anchor and the unlinked alias is reported.

* Embedding a block writes (or reuses) its anchor as part of the embed insertion (D4).

### 5.7 Block moves and link healing

* **Move operation.** Dragging a block to another note (or "Move block to…") carries its `^block-id` anchor with it. The core:

  1. plans the move and lists every referrer of `[[Src#^id]]` and `![[Src#^id]]`;

  2. records intent in the local journal with the expected revision of the source, destination, and each referrer, plus `(source_block_id, destination_path, fingerprint)` for every moved block;

  3. writes the destination with the block and its anchor (**the commit point**), binding the indexed destination blocks to their `source_block_id` values from the journal so a concurrent watcher scan before step 6 never mints duplicate IDs;

  4. rewrites referrers with revision-checked writes;

  5. removes the block from the source;

  6. appends the owner-change `identity.transition` event and clears the journal.

* **Crash recovery** rolls forward from the journal. If a revision changed since planning, the move is shown as incomplete with two actions, Finish and Dismiss (D131). Data is never lost: the worst case is a block present in both notes. A failure before the commit point changes nothing.

* **Resolution.** The index updates the block's `file_id` as soon as the destination write is indexed, so every reference by ID resolves to the new note immediately (see `block_resolution` in Appendix A). The referrer rewrite then makes the Markdown correct for other tools. Blocks without an authored anchor have no Markdown references to rewrite.

* **Extract to a new note (D80).** A variant of the move whose destination is a new note and whose source keeps an embed in place. It is specified with the constructors in 5.9 and built with them.

### 5.8 Migrations

Built after Milestone 1, in W5 (D75); listed here because migrations share the patch path.

* **Spec.** `.notes-app/migrations/*.json` holds an ordered list of steps: `rename_predicate`, `rename_field`, `remap_value` (old values to new for a field), `split_slot` (turn a text field into typed links), and `change_storage` (`{ "field", "from": "markdown" | "app", "to": "markdown" | "app", "placement"?: "frontmatter" | "inline" }`; when omitted, `placement` defaults to the schema's declared placement or `frontmatter` at file scope and `inline` at block scope, and entities whose scope-placement combination is not representable under D70 are skipped with a diagnostic). Run it from the app or with `notes migrate <id>` (W5).

* **Dry run first.** Every run starts with a deterministic plan: the affected files, the exact byte-span patches, the matching edits to schema and predicate files, and files that cannot be changed (a dirty open note, an external lock, mixed line endings that cannot be preserved). Nothing is written until the user accepts the plan.

* **Execution.** Each file is patched with a revision check and BLAKE3 verification, using the local journal pattern from 5.7 so an interrupted run resumes or rolls back. A run is atomic per file, not across files: skipped files are listed and the command exits non-zero. A `migration.apply` catalog event records the migration ID, a hash of its spec, and the result, so it is not applied twice and other devices can see it ran (D35).

* **Scope.** Migrations change declared names and values in note text and app storage. They never delete a note and never change prose.

### 5.9 Constructors

Built after Milestone 1, in W1 (D75), because their triggers are editor and workspace interactions.

* **Spec.** `x-notes.constructor` has `path` (a template such as `Entries/{{slug}}.md`), `properties` (initial values, including whatever the schema's match rule needs), and `body` (a Markdown skeleton). Templates substitute `{{slug}}`, `{{title}}`, and `{{property}}` values literally and run no code (D37).

* **Triggers.** Clicking an unresolved link, the command palette, `/instantiate <schema>` in the editor, or the extract command below. A constructor may instead target a heading block inside the active note: the skeleton is inserted as a child block with a revision-checked patch.

* **Schema hint from a predicate (D79).** A trigger may pass a schema hint, an ordered list of schema IDs. Clicking an unresolved link that is the value of a declared predicate passes that predicate's `range` list (6.1). This covers an authored property (`predicate:: [[Target]]`) and a link inside a promoted scope (D39), where the predicate is the one whose edge the link became. A link that yields edges for several predicates passes their ranges joined in registry order without repeats. A link with no predicate, or a predicate with no `range`, passes no hint.

  * Only schemas that declare `x-notes.constructor` are candidates. If the hint leaves exactly one, it is pre-selected, and the person confirms or changes it. If it leaves several, the picker lists those first in hint order and pre-selects none. If it leaves none, the picker shows every constructor schema, and with no constructor schemas the unresolved link creates a plain note as before.

  * A hint changes only what the picker offers. It never creates a note silently, writes no property by itself, and the link text is untouched. The new note gets whatever its constructor's `properties` say, and that is what makes it satisfy the `range` check. A constructor whose properties would not match the range schema is still allowed, and the range diagnostic then appears as usual.

  * The unresolved edge already records its predicate and origin (6.1), so the hint needs no extra index data. Triggers from the palette or `/instantiate` pass no hint.

* **Extract block to note (D80).** The command `block.extract_to_note` (palette and block context menu; people bind keys through `keymap.json`) turns a block in the active note into a standalone note and leaves an embed behind. It reuses the move machinery of 5.7 with a constructor as the destination:

  1. **Choose.** The target is the heading block or other block at the cursor, with its descendants. The person confirms a title (a heading's text by default, otherwise the block's first line) and a schema, or "none" for a plain note. The destination path comes from the constructor template or, for none, the source note's folder, with the usual no-overwrite rule below.

  2. **Plan and preview.** The core lists the referrers of every anchor and heading link that points into the extracted subtree, any same-note links inside it that will need a note name, inherited values from ancestor scopes (5.1) that the new note will no longer inherit, and links that were promoted edges only because of an ancestor scope (D39). The person sees this list before commit. A "carry over" option writes selected inherited values as properties of the new note, and nothing is copied by default.

  3. **Create (the commit point).** The new note is written with the constructor's skeleton, then the extracted content verbatim. Properties authored on the extracted block itself become file-level properties of the new note, placed as the schema declares (D70). For a heading, the heading line becomes the title and is not repeated, and descendant heading levels shift so the extracted level becomes the top. Block anchors in the subtree move with it. Every extracted block—including unanchored blocks and headings (D18)—keeps its existing catalog `block_id` via an owner-change `identity.transition` event in step 6, so `storage: app` properties travel with the extracted blocks just as in 5.7 (D98). Only newly synthesized skeleton blocks from the constructor get new IDs.

  4. **Heal.** Referrers of the moved anchors are rewritten to point into the new note exactly as in 5.7. Two further rewrites are specific to extraction and are not part of a plain move. Links by heading path into the extracted subtree are redirected to the new note (headings carry no anchors, D18). Same-note links inside the extracted text are rewritten to name the source note, so they keep resolving.

  5. **Replace.** In the source, the content becomes `![[New Title]]`. A heading block keeps its own heading line and the embed replaces what was under it, so outline entries and `[[Source#Heading]]` links stay valid. Any other block is replaced by the embed. If the source is open, the replacement goes through its session as one transaction.

  6. Appends the owner-change `identity.transition` events (D80) and clears the journal.

  * Crash recovery, failure before the commit point, stale-revision handling, and the worst case (the content present in both notes) are exactly those of 5.7. An extraction spans several files, so it is not one editor undo step. The preview is the safeguard, and a person can turn it off for a schema they trust.

  * Embeds are not promoted (6.1), so a promoted edge that came from the source's own scope can be lost on extraction. The preview names it, and the new note can declare its own scope if the person wants it back.

* **Safety.** Paths are normalized, must stay inside the vault, and never overwrite: an existing path gets a numeric suffix or a prompt. Missing folders are created. The schema's seed defaults (D34) are written into the new note here and nowhere else. Block IDs are minted by the normal catalog path after the file is written, so a skeleton carries no generated IDs.

## 6. Stage 3 — Typed queries, formulas, and relations

* **In plain words.** Let users write small formulas and saved views. The core turns them into safe, parameterized queries over the index. The UI sends typed requests and gets rows back; it never sends SQL or formula text to be run.

* **Build order.** `docs/build-playbook.md`, slices 3.1 to 3.10: expression parser and checker, Rust evaluation with optional SQL pushdown (D137), index caches, predicates, collections and metrics, shapes and guards, derivation rules, saved views and live queries, link disambiguation, benchmarks.

* **Done when.** The test group "Formulas" passes. Every cache table equals its oracle (the Appendix A view, or the named code oracle, D104) on the sample vault and on random edits, run with at least two predicate keys. Exceeding a limit gives a diagnostic and `null`, never a partial value.

* **Expression language.** Formulas use a bounded expression syntax, never SQL (D3). The core evaluates them in Rust over rows from typed queries, and may push a filter down as parameterized SQLite over the derived views in Appendix A when the result is identical (D137). Schema-provided SQL is never executed. The renderer sends typed filters, view IDs, and formula IDs, never SQL or formula text (D132).

* **Grammar.**

  * Literals, `property("key")`, `backlink_count`, `in_degree`, `diagnostic_count`, arithmetic, comparisons, boolean operators, parentheses.

  * Functions: `min`, `max`, `coalesce` (first non-null), lazy `if(condition, then, else)` (boolean condition, compatible branch types), `today()`, `days_between(a, b)` for dates (D21), and `nearest("<predicate>", "key")` (D60).

  * Collections: `count(structural_children where expr)`, `count(incoming("<predicate>") where expr)`, `count(outgoing("<predicate>") where expr)`, `count(tasks where expr)`, plus `structural_child_count`, `incoming_count("<predicate>")`, `outgoing_count("<predicate>")`, `task_count`, `completed_task_count`, and `task_progress`. `relational_children` and `relational_child_count` are shorthands that a schema binds with `x-notes.children` (D55).

* **Collections.** `structural_children` are child blocks in the same note. `relational_children` are the notes that point at the current note through the predicate its schema names in `x-notes.children` (D55); the app has no default predicate for this. `incoming(p)` and `outgoing(p)` are the one-hop collections for any declared predicate `p`. Inside a filter, `property("key")` reads the candidate's effective properties: block properties for structural children, note properties for relational children, task properties for tasks. At note scope, `tasks` means all tasks in the note; at block scope, tasks in that block's subtree.

* **`nearest` (D60).** `nearest("<predicate>", "key")` returns the effective value of `key` from the closest note reached through the predicate's closure (`ancestors`, fewest hops first) that has one. If several notes at the same distance have different values it returns `null` with a conflict diagnostic naming them, and if they agree it returns that value. It is bounded by the predicate's `max_depth` and the scan limit, reads file-level effective properties, and is read-only. It works in formulas, derivation rules, and view fields, and the existing cycle check covers it. It gives class-like value inheritance field by field and visibly, without a second inheritance axis. What counts as "has a value" is fixed by D71: file-root authored Markdown and app values, derived values (D29) and virtual relation mirrors count, and block-scope values never do. A seed default (D34) does not, because it is not asserted, so a default can never stop the walk at the nearest note.

* **Closure collections.** `ancestors(predicate)`, `descendants(predicate)`, and `related(predicate)` follow a declared predicate (6.1), bounded by its `max_depth`. They work wherever `structural_children` does, together with `any(collection where expr)`, `all(collection where expr)`, and `is_empty(property("key"))`. The same limits apply.

* **Metrics.** `backlink_count` is the number of unique other notes with prose links or embeds to the note; self-links are excluded (D20). `in_degree` counts incoming stored relation edges: the `relation_edges` rows with origin authored, promoted, or both. The virtual rows that `inverse` and `symmetric` add are for traversal and display and are never counted (D136). `task_progress` is completed divided by counted tasks and returns `null` when there are none. That empty-rollup diagnostic is `info` severity and hidden by default, so large tables are not flooded. `diagnostic_count` is the number of warning-or-worse diagnostics on the note's own scopes (file root and blocks), from parsing, schema validation, shapes, and storage checks. It never includes diagnostics produced by evaluating a formula or a transition guard, so a guard cannot depend on itself, and the cycle check treats it as a leaf. When a shape condition (`requires_if`) is evaluated, the count also leaves out every shape diagnostic, so a condition cannot depend on its own result; shape diagnostics still count everywhere else, including views, formulas and guards (D74).

* **Null and errors.** Missing values propagate as `null`; filters keep only `true`. Non-numeric arithmetic or `min`/`max` operands, incompatible types, and division by zero return `null` with a diagnostic. **Unavailable names (D55).** A name that cannot resolve (an undeclared predicate ID, `relational_children` with no `x-notes.children`, an unknown metric) is a compile-time error reported once on the schema or view that holds the expression, and every cell that uses it is `null` without a per-cell diagnostic. A declared predicate with no edges yields zero or an empty collection, not an unavailable value. A value that is unavailable only because the index or a cache is still building is `null` with an info diagnostic and refreshes through the live-query delta.

* **Cycles.** Detect recursive evaluation with an `(entity_id, property_key)` stack, where the entity is a note or a block. A block-level rollup over child blocks of the same key is not a cycle.

* **Limits.** 4,096-byte expression, 128 AST nodes, depth 16, four nested collection filters. The 10,000-row limit is the maximum number of candidate rows a single filter may scan for one result cell. Exceeding it makes that cell `null` with a diagnostic; it is never a partial value. Queries stream and are not capped by this limit. Whole-query limits are set after profiling (D14).

* **Index caches (D42).** SQLite cannot push a filter into a recursive CTE or a window-function view, so a table view over a large vault would materialize everything first. The indexer therefore maintains real tables on the single writer thread, in the same transaction as the parse: a `cache_block_ancestry` closure table (its oracle is the `scope_ancestry` view), a `cache_effective_properties` table, a `cache_relation_closure` table (bounded by each predicate's `max_depth`), and a `cache_promoted_edges` table (6.1). The `cache_` prefix keeps a cache from sharing a name with an Appendix A view (D126). The Appendix A views stay as the reference definition and as the test oracle where one exists, and three caches use a named code oracle instead (D104): a regression test compares each cache with its oracle on the sample vault and on a randomized fixture after incremental updates. Text and tag search use an FTS5 table, not the `properties` rows. All of it is derived and rebuildable. Stage 3 benchmarks (slice 3.10) decide which caches are needed first; none changes a stored format. No public numbers compare closure tables with the property-row layout on large SQLite datasets, or confirm that an outer filter reaches the base tables through a recursive CTE, so the benchmark uses fixtures at 50 thousand, 500 thousand, and multi-million rows and checks `EXPLAIN QUERY PLAN` for the filter placement.

* **Cache refresh cost (D58).** On an edge change the writer recomputes only the nodes that can reach, or be reached from, the changed edge within the predicate's `max_depth`, in the same transaction. The Stage 3 benchmark records the full rebuild time, the incremental time per edit at depths 3, 12, and 32, a bulk import and a migration touching 10 thousand edges, and the writer thread's transaction latency during each. The result decides whether a predicate's closure is kept eagerly or computed lazily on read (marked stale, bounded query). No target is set until hardware fixtures exist. The renderer never waits on a refresh: affected rows show a refreshing state.

* **Relation mirrors.** A schema field can declare `mirror: "children"`. Note A with `parent:: [[Alpha]]` makes `Alpha` expose a virtual `children` property. Formulas reach it as `incoming("parent")`, or as `relational_children` when the schema declares `x-notes.children: "parent"`. `parent` is the example's own property name, not a name the app knows. Writing the reciprocal link into Markdown frontmatter requires an explicit edit.

* **Rollups and views.** Virtual rollups (`task_progress`, `backlink_count`) and mirrors are SQLite views and compiled formulas (Appendix A). They never touch the `.md` file.

* **Typed Host APIs.** Tauri exposes typed commands and events; SolidJS uses generated bindings. Effective-property responses carry value, type, source, depth, and diagnostics. Live-query subscriptions accept typed filters and formula IDs and return row deltas.

### 6.1 Predicates

* **Registry.** `.notes-app/predicates.json` declares link-type properties by name. Each entry may set `inverse`, `symmetric`, `transitive` (with `max_depth`, default 12), `acyclic`, `cardinality` (`one` or `many`), `inherits` (offers the predicate as an inheritance axis, 5.1), and `domain` and `range` as lists of schema IDs. A schema ID means "the note matches this schema" (D26). Appendix B has an example.

* **Effects.** An inverse or symmetric predicate adds virtual rows to the SQLite relation views, and nothing is written into Markdown unless the user edits it. Transitive closure uses a bounded recursive query, or the maintained `cache_relation_closure` table (6, D42) when the benchmark requires it. A broken `acyclic`, `cardinality`, `domain`, or `range` yields a non-blocking diagnostic with the source span.

* **Undeclared links.** A link property with no entry is a plain relation: incoming links are listed under the same property name. No predicate is required for anything to work.

* **`mirror`.** The schema-level `mirror` annotation stays as shorthand for declaring an inverse.

* **Link promotion (D39).** A predicate may declare `promote`, a list of scope selectors. A selector is either a `where` expression over the effective properties of the block that holds a link (so a property on a heading reaches its whole subtree by inheritance, 5.1) or a `heading` name matched against the enclosing headings. Every prose `[[wikilink]]` inside a matching scope becomes an edge of that predicate from the note to the link target, and the inverse is projected as usual. Links elsewhere in the note stay ordinary mentions. Embeds, code, and the text of embedded slices are not promoted, because a link belongs to the note that holds its text. One link may match several predicates and yields one edge for each.

* **Promoted edges are virtual.** Promotion only reads. It never writes or rewrites prose. Each edge records origin `promoted`, the block, and the link's byte span, so the inspector can show where it came from and jump to it. If the same target is also written as an authored property, the two merge into one edge that lists both origins. Promoted edges count toward `in_degree`, closure, and the `acyclic` and `cardinality` checks, and a violation is reported on the link's span. An unresolved target appears as an unresolved edge, which a constructor (5.9) can fill, with the predicate's `range` offered as the schema hint (D79). Example, with a predicate that declares `promote: [{ "where": "property(\"role\") == \"summary\"" }]`:

```markdown
## Summary
role:: summary

A group made up of [[Beta]] and [[Gamma]].

## Background

See also [[Delta]].
```

The two links under Summary become edges of the declared predicate. The link under Background stays a mention.

### 6.2 Derivation rules

* **Shape.** `rules/*.toml` may hold `[[derive]]` entries beside the visual rules. `when` uses the same expression grammar, and may read at most two relation hops. `set` lists literal key/value pairs. The result is a virtual property with source `rule:<id>`.

* **Behavior.** Derived values are read-only. They appear in the inspector under Computed, and queries, views, and visual rules can use them. They are never written to Markdown. An authored value for the same key always wins, whether it is set on the note itself or inherited from a parent scope (D85), with an info diagnostic. A schema field that declares `formula` is a derived value of the same kind and follows the same rules, on the note being viewed and on a linked note read through `nearest` alike (D153). Two derivers (two rules, or a rule and a formula) giving the same key different values is a conflict with no effective value (D29).

* **Safety.** No SQL, the formula limits, and a cycle check over the rule dependency graph. Rules in a cycle are disabled with a diagnostic naming them.

* **Errors (D64).** A rule that cannot compile (grammar, an unknown name, a limit, a cycle) is reported once as an `error` diagnostic on the rule file, with the file and line, and appears in the Problems view and the rule editor. It is never repeated on notes, and the rule yields no values. A rule that compiles but fails on one note (a type error, division by zero) yields no derived value for that note and a `warning` on that note, attached to the key and tagged `rule:<id>`. The inspector's Computed section shows the failed rule and the reason. Repeated failures of one rule across many notes are summarized by count in the Problems view.

### 6.3 Saved views

* **Spec.** `.notes-app/views/*.json` holds `id`, `name`, `kind` (`table`, `list`, `board`, `tree`, `graph`), `source` (the focused note, or notes or blocks matched by schema, folder, tag, or an expression), `fields` (each entry a property key, a formula ID, or an intrinsic field written `{ "file": "name" }`, `{ "file": "path" }`, or `{ "file": "modified" }`, D96, D97), `sort` (an ordered list of `{ "field": "<key>" | { "file": "<name>" }, "dir": "asc" | "desc" }`), `group_by` (for a board, its column field), kind options (a tree's required `predicate` and optional `dir` (`"incoming" | "outgoing"`, default `"incoming"`) and `depth` (default predicate `max_depth` or `12`, D125); a graph's edge predicates), and `rules` (visual rule IDs). The spec compiles to typed filters and formula IDs, never SQL.

* **Write-backs.** `on_drop` (for example `{ "set": "status" }`) and `on_connect` turn a drag into a property patch through the same revision-checked path as the inspector (5.5). A stale revision conflicts. The view has no write path of its own (D30).

* **`on_connect` (D56).** It applies to views that draw edges (graph, tree, and board cards with links). Dragging from A to B writes an edge from A to B: a link to B in A's property named by the predicate, at the scope of the dragged node (a note, or a block). `on_connect` is `{ "predicate": "<id>" }` for a fixed predicate or `{ "prompt_predicates": [ids] }` to ask, and a one-entry list skips the prompt. A tree view defaults to its own predicate. The write goes to the drag origin; to author the edge from the other end, drag the other way. If the property is app-stored (`storage: app`), the write is a catalog event instead of a Markdown patch. Domain, range, and cardinality are checked first and shown as a non-blocking warning, since validation never blocks. A `cardinality: one` predicate that already has a value asks before replacing it, in two steps (D63): the first request returns `confirmation_required` with the existing value and its revision and writes nothing; after the user confirms, the same request is sent again with `replace_of` set to that existing value. The core rejects it as a conflict if the current value differs. The core keeps no pending state, and the CLI uses `--replace`. A bare replace flag is not accepted, because a stale view could overwrite a changed value. A symmetric or inverse predicate writes once, and the other direction is projected.

* **Tree roots and parents (D90, D91, D125).** A tree view's root is the reference note of its panel (W1), and a note with several parents is drawn once at its shallowest depth with an "also under N" marker. `predicate` is required unless inherited from a saved view (`{ "view": "<id>" }`), while `dir` (default `"incoming"`) and `depth` (default predicate `max_depth` or `12`) are optional (D125).

* **Default fields of an in-memory view (D96).** A `list` or `table` panel (D84) has no saved `fields`, so the app derives them from the panel's rows and declarations. No property name is built in. Only three **intrinsic fields** exist, and they come from the file, not from any declaration: `name` (the file name without its extension), `path` (the vault-relative path), and `modified` (D97, the file's modified time as the filesystem reports it). They are read-only, cannot collide with a property key because they are written as `{ "file": "<name>" }`, and the list grows only by a recorded decision. In-memory views over notes get these defaults:

  * **`list`:** one column, `{ "file": "name" }`. The row shows its `path` as secondary text, which is part of how the row is drawn and not a second field. `modified` is not in the list default, but a person can add it from the column menu.

  * **`table`:** `{ "file": "name" }`, `{ "file": "path" }`, and `{ "file": "modified" }`, then up to four property columns when exactly one schema applies to every row (D59). Those are that schema's properties, required ones first and then the rest, each group in schema order, skipping properties whose value type is an object or a list of objects, because a cell cannot show them. When no schema applies to every row, or more than one does, the table shows only the three intrinsic columns. The column menu in the header lists every declared property for the rows, so the person adds more.

  * **Sort:** `name` ascending (case-insensitive, NFC), then `path`. There is no grouping.

  * **Blocks:** a panel whose source yields blocks is a saved view (D84), so it has its own `fields` and gets no default.

  * **Save as view** writes the columns as they were at that moment, as an explicit `fields` list. The saved view does not change when a schema later does.

  * **Changes before saving (D100).** Adding, removing, or reordering a column and changing the sort are kept for that panel on that device, across restarts, in workspace state. They are not written to any synced file until Save as view, and Save as view leaves the panel and its local change as they are. Reset columns removes the local change.

  * **`modified` (D97).** It is the file's modified time from the filesystem, stored in `files.modified` as whole milliseconds since the Unix epoch in UTC, taken from the file stat made when the indexer reads the file. It is refreshed whenever the file is reindexed or its stat changes, including a change that leaves the content hash the same. It is not the time of the last edit by a person. Sync providers, git checkouts, and restores can reset it, and the app does not try to correct that. It is shown in the person's local time zone, sorts as a number, and is read-only. A missing or unreadable stat gives an empty value that sorts last, with no diagnostic, because the file itself is fine. There is no `created` field, because creation time is lost in more situations and no cross-platform source is reliable.

* **Where they appear.** Any panel can show a view (W1). A `list` or `table` panel is an in-memory view of its source (D84). A fenced `view` block inside a note draws a view in place (D99). Opening a folder, tag, or search with no saved view generates one in memory, and "Save as view" writes the file. The graph kind is drawn by W6.

* **View blocks (D99).** A fenced code block whose info string is `view` draws a view inside the note, and the Markdown stays unchanged. Its body is one of two things.

  * **A saved view's ID** alone on one line, which draws that view from `.notes-app/views/`. An ID that does not exist draws a placeholder with a diagnostic.

  * **An inline spec,** a JSON object. It needs only `kind` and `source` (plus `predicate` for `tree` views, with `dir` and `depth` optional per D125). It has no `id`, because nothing else can refer to it, and no `name` is required, though a `name` is shown as the block's caption. A member the spec leaves out takes the same default as an in-memory view (D96): `fields`, and `sort` of name then path. A member with no sensible default (a board's `group_by`, a tree's `predicate`, a graph's edge predicates) is required, and a block that lacks one draws a placeholder naming it. An `id` in an inline spec is ignored with an info diagnostic that says to put a saved view's ID in the block instead. Save as view on a block writes a file with a generated ID and leaves the block as it is.

  * **Reference note.** In a view block, `"focus"` and a tree view's root mean the note that contains the block, not the note that has focus, so the block draws the same rows wherever the note is shown. A block whose source is a folder or a tag does not use a reference note.

  * **Where it draws.** In every place the app draws a note's content. In Live Preview it is a block widget from the decoration state field (7.5), interactive, and its write-backs use the patcher (D30). While the cursor is inside the fence, the source shows (D6). In a transclusion (7.3) it draws as the same widget and is interactive when the mirror is live and static when the mirror is static. In a hover preview it is static and read-only, shows at most the first 20 rows, and says how many more there are. Rows are notes and their fields, never other notes' text, so a view block cannot embed itself and creates no cycle.

  * **Where it does not draw.** Outside the app. Other Markdown tools see an ordinary code block, and Obsidian export (4.6) writes the Markdown as it is, with `.notes-app/` omitted, so a saved view's ID would not resolve there. The roadmap plans no rendered-HTML output. Adding one would need its own decision on how a view's rows are frozen into it.

  * **Local changes.** A view block has no saved local state. Sorting by a header in the widget lasts for the session. To change the block, edit its spec, or save it as a view and use the ID.

### 6.4 Link disambiguation

* **Policy.** A link-type field may set `disambiguate_by`, a list of property keys such as `["group", "based_on"]`. While completing `[[Al` inside that field's value, candidates whose values for those keys match the current note's values rank first. Completion in prose has no field, so it has no such ranking (D150).

* **No silent re-pointing (D36).** Bare-name link resolution follows the rules other Markdown tools use, so a vault resolves the same everywhere. `disambiguate_by` changes only completion ranking and the suggestion offered for an ambiguous link. Picking a candidate writes the link form that is unambiguous in other tools (the full note name or path).

* **Diagnostics.** A bare link that matches several notes is reported as ambiguous, with a fix that offers the candidates. Alias collisions follow the pair rule below. These are note aliases from frontmatter, not block aliases.

* **Alias links (D57).** A bare `[[X]]` resolves by file name or path, as other Markdown tools resolve it. An alias is not a link target. If `[[X]]` matches no file and exactly one note declares alias X, the link stays unresolved and gets a fix to use `[[Target|X]]`. Completion lists aliases and inserts that piped form, which is also what `canonicalize_aliases` writes. When a file name equals another note's alias, the file name wins and the alias still completes.

* **Collisions across policies (D57).** Notes A and B share an alias. A schema's keys are the `disambiguate_by` keys of its link-type fields, in field declaration order with repeats dropped. Each candidate's completion label is its name followed by `key: value` for the candidate's own schema's keys that have a value, in that order (D150). The pair is distinguishable when some key declared by either schema has a value on both notes and the values differ. Otherwise both notes get an alias-collision diagnostic that names the keys compared. If neither schema declares keys, any identical alias collides. The rule is symmetric and evaluated per pair, so changing one schema's keys only changes pairs that include its notes.

## 7. Stage 4 — CodeMirror sessions, live mirrors, and Live Preview

* **In plain words.** Each open note gets one editing session that every view of it shares: the text, the revision, and the undo history. A spike proves the idea first. After the spike come Live Preview, mirrors of single blocks inside other notes, handling of outside changes, and undo that spans the Markdown and the catalog.

* **Build order.** `docs/build-playbook.md`, slices 4.0 to 4.6. 4.0 is the spike (7.1). Continue past it only if every criterion there is met.

* **Done when.** The spike criteria in 7.1 are met, per platform (D107). The test group "Editor and live mirrors" passes. Edits in a mirror save only the note the mirror shows.

### 7.1 Spike (gate)

Before building the rest of the stage, prototype two views of one note, one block slice, one nested cross-note embed, and the slice-split validation. Continue only when:

* changes and saves converge;

* selections remain usable;

* shared undo works;

* external changes follow the conflict rules in 7.6;

* the slice-split check meets its latency target (measure the WASM validator and the IPC alternative; D16);

* typing in a large note (about 10,000 words) holds the frame budget with debounced `LiveDoc` sync, and, if it does not, with incremental reparse (7.2);

* a dashboard of 50 mirrored blocks scrolls without layout thrash under static-until-focus mounting, and the handoff from static to live keeps the caret, selection, and IME state (7.3);

* the decoration and IME behaviors of 7.5 each have their own result (D23, decorations part; the styling part is the W2a probe, D102): block widgets, embeds, math, tables, and folds come from a `StateField` and keep scroll position and measured heights stable; inline replaced markers are in `atomicRanges` and the cursor skips them; the composing line's decorations do not change during IME composition; a change to how the document is drawn waits for the composition to commit; a cancelled composition leaves the committed text intact. Each is recorded as `pass`, `fail`, or `not run`, so a partial result names the items still open;

* the WASM Comrak build's size and parse time are measured on a corpus next to `@lezer/markdown`, since no public numbers were found. Lezer is not a substitute: it emits a flat block sequence without heading sections.

**Results are per platform (D107).** The spike report records each criterion for each platform: macOS (WKWebView), Windows (WebView2), and Linux (WebKitGTK). A cell is `not run`, `pass`, `fail`, or `partial`, and `partial` carries a note saying what was and was not covered. The IME items are `pass` only with a real input method on that platform, and a simulated composition is `partial`. The gate is passed on a platform when every cell for it is `pass`. Until the Windows and Linux cells are run, Stage 4 results are claimed for the platforms that passed, and the others are not claimed.

### 7.2 Sessions

* CodeMirror 6 with `@lezer/markdown` is the editor engine for note panes, transclusions, and later the canvas editor. Markdown text stays the document source.

* **One canonical source session per note**, keyed by the vault ID and the note's catalog entity ID (D52, D67). A file that is not yet indexed uses the vault ID plus its path until its ID is minted. An in-app rename keeps the ID through its identity transition, so the session continues. An external rename detaches the session, which keeps its draft and shows the file as missing until the user confirms the relink (5.1). The session owns the revision, the ChangeSet stream, and shared undo/redo history. Each pane or embed has its own `EditorView` state; selection and viewport are per view.

* The outer editor binds to its host note's session. Each transclusion binds to the target note's session, including nested ones. Edits inside Note B's embed in Note A save Note B only, with Note B's own revision and atomic save.

* Sessions emit ChangeSets tagged with source note and origin, so a Yrs source can replace the session source later (W7).

* **Live parse.** The core keeps a `LiveDoc` per open session, fed by the ChangeSet stream through `SourceOffsetMap`, and reparses with Comrak. It returns live block ranges tagged with the session revision; the UI discards stale responses. The SQLite index stays derived from saved files.

* **Cost control (D44).** The slice-split check runs on the target slice only, synchronously, because the slice is small. The full-note `LiveDoc` sync is debounced (about 150 ms of idle, tuned in the spike) and coalesces ChangeSets. If profiling shows that is not enough, `LiveDoc` may reparse only the dirtied top-level blocks and shift the offsets of the rest. That is allowed only with conservative boundaries (a change that touches a fence, a list, a table, a blockquote, a link reference definition, or front matter reparses the whole note), and a differential test must show it matches a full parse on a corpus and on randomized edits. Full reparse remains the reference. The buffer behind `LiveDoc` is chosen in the spike (a rope such as `ropey` or `crop`, or the plain buffer). Its line-break rules must match the terminator table (LF, CRLF, and lone CR), and it must offer cheap UTF-8 to UTF-16 conversion. A rope tuned for LF and CRLF only would mis-map lone-CR files.

### 7.3 Live mirrors and block embeds

* Any paragraph, task, or section can be embedded in any number of notes. Editing any copy updates the source `.md` file and every other open mirror. Checking off a task in a note that embeds it patches the source file and streams the change to every other open pane that shows that block.

* **Syntax.** Cross-note embeds are written `![[Note#^block-id]]`. `![[#^block-id]]` is the same-note form, as in Obsidian. Inserting an embed writes or reuses the portable anchor in the target note (D4). Headings embed as sections.

* **Binding.** Resolve a block embed by block ID through the alias chain, then render its slice against the target note's full-document session. Map child ChangeSet positions into the full document. Keep slice bounds mapped through edits elsewhere and recompute them from the live parse after edits and moves. If the target moves or disappears, resolve it again by ID. Missing or ambiguous targets are read-only and show a message; no edit is applied at stale offsets.

* **Split rejection.** Reject an edit that would split a single-block slice into several structural blocks. Explain how to open the source note or convert to the containing section embed. Splitting from the source note is allowed. The check parses the post-edit slice text with the same Comrak build compiled to WASM (default; the spike decides, D16). Running it in the webview needs `'wasm-unsafe-eval'` in the content security policy (D110). Authoritative ranges still come from the core after the live parse.

* **Mounting.** Mirrors mount an editor only while in or near the viewport and render static output otherwise (D7). The count of mirrors is not limited. Canvas cards always mount on focus only (D7, `W6`).

* **Static until focus (not adopted).** Mounting a full `EditorView` for every mirror near the viewport can cause layout thrash while scrolling a dashboard. The alternative is to render every mirror as static output and mount an editor on pointer-down or focus, flushing and tearing it down on blur. Task checkboxes then dispatch the same revision-checked task patch without any editor. This depends on the static render matching Live Preview exactly, so it uses the same token set and the same decorations pipeline, and the spike (7.1) must show no visible jump or lost selection at the handoff. If it fails, keep viewport-bounded mounting. **Outcome (2026-12-15):** not adopted. The spike measured live mirrors inside budget, and no static render matches Live Preview exactly, so mirrors keep viewport-bounded mounting (D7, `docs/spikes/stage-4-editor.md`).

### 7.4 Cycles

Pass a path-scoped `Set<CanonicalNoteId>` down embed rendering. On re-entry (a note or block that would recurse), show a cycle placeholder instead of mounting another editor. Sibling embeds get independent ancestor sets.

### 7.5 Live Preview decorations

* The editor does not re-render the document while typing. It keeps the incremental `@lezer/markdown` syntax tree and applies view-only `Decoration.replace` ranges that hide Markdown markers (`**`, `#`, `[[`, `]]`, and similar) on lines not touched by any selection range (D6).

* Line-level styling (heading size, list indent) applies whether or not the cursor is on the line. Only marker visibility toggles with the cursor, so line heights do not shift when the cursor enters or leaves a line.

* Decorations never change the stored document; text stays byte-for-byte as written, and copying yields raw Markdown.

* Decorations rebuild only for changed ranges in the visible viewport. During IME composition, the composing line's decorations do not change.

* Decorations that span line breaks or change vertical layout (block widgets, embeds, math, tables, folded regions) are provided by a `StateField` through `EditorView.decorations`, never a `ViewPlugin`, because the viewport depends on block heights and plugins run after it is computed. Widgets are immutable: a change creates a new `WidgetType` whose `eq()` lets the view reuse the DOM. Inline replaced markers are also listed in `EditorView.atomicRanges` so the cursor skips them. Changes to how the document is drawn wait until an IME composition commits, and a cancelled composition leaves the committed text intact. Confirm each in the Stage 4 spike (D23, decorations part; 7.1 lists them).

* Block ranges stay Rust-authoritative; Lezer ranges are never used for indexing or patching.

### 7.6 External changes and undo

* A session is **clean** when it has no edits since its last successful save (pending autosave counts as dirty). Clean sessions reload after an external change. Dirty sessions keep their draft and show a conflict. Nothing is silently merged or overwritten. The app's own writes are recognized by write tokens.

* **Three-way compare.** When a dirty session conflicts with an external change, the conflict view offers a compare of the session's base revision, the draft, and the file on disk. The user picks per hunk, and nothing is applied until they confirm. It is the same surface when Yrs state conflicts with an unmarked external edit (W7).

* Inspector and task edits on an open note are session transactions and enter undo history. For values stored in the catalog, and for moves between stores, see the next bullet (D98).

* **Undo across stores (D98).** Cmd+Z undoes the last thing the person did in a note's session, whichever store it touched, and it never rewrites history: the catalog is append-only, so undoing an app value appends a new event. Until Stage 4 there are no sessions, so inspector edits are not in undo history at all (D22). This section is specified for vaults with collaboration off. With collaboration on, see W7 and D108.

  * **A step.** Each inspector, task, or transition action on an open note is one **step**. A step has a text part (a CodeMirror transaction, as now), an app part (for each changed app value: the entity, the key, the value before, the value after, and the head event IDs the action wrote), or both. Typing creates text-only steps. A transition batch (D95) is one step. The session keeps one ordered history, so undo and redo follow the order the person acted in. An implementation may keep CodeMirror's history for the text parts and a parallel list for the app parts if the order is the same.

  * **Undoing an app part.** It appends a `property.set` that restores the value before the step, or `{ "key", "remove": true, "heads": [...] }` (4.3, D147) when there was no value before. It is revision-checked against the head event IDs the step wrote (4.3). If another event for that key has landed since, from another device, the CLI, or a conflict resolution, the undo is refused. Nothing changes, the step is discarded from history with a notice naming the key, and the next Cmd+Z undoes the step before it, so a stale step never blocks the ones under it. Redo does the same in the other direction.

  * **All or nothing.** A step with both parts is undone whole or not at all. The app part is written when the step happened, not at save, so undoing it is a durable catalog write at once. The text part is a buffer change that the normal save writes. Undoing writes the app part first and applies the text part only if that write succeeded.

  * **Moves and promote or demote (D52, D62).** A move value, promote, or demote stays inside one note, so it is one step in that note's session. Content that moves between notes is a block move (5.7), which is not an undo step, and a block's properties travel with it: Markdown properties as text, and app values by the block's ID, which a block move keeps. A move value, promote, or demote is one step, and undoing it is the reverse move through the same journaled path: write the original location, verify, then retire the other. It is not atomic across stores. If the app closes between the two parts, the value is in both stores and is reported as the existing storage-authority conflict, which running the undo or the move again finishes. A value is never lost, and an undo that finds the destination already holding a different value is refused like any move (D52).

  * **What is not a step.** Layout changes, migrations, constructors, block moves, and extract to note are not editor undo steps. Block moves and extraction span several files and have their own journal (5.7, 5.9), and migrations have theirs (5.8).

  * **Outside events.** A catalog event for an open note's key from another device or the CLI does not clear the session's history, but it makes any step that wrote that key stale. CLI patches to the note's Markdown still clear it, as above.

  * **No session, no history.** A note with no open session has no undo history, so an inspector edit made without one cannot be undone with Cmd+Z.

* CLI patches to a clean open note are revision-checked, apply to all views without entering history, and clear that session's undo history.

* Remote Yrs updates apply with `addToHistory: false` and a remote-origin annotation that prevents echo to Yrs.

## 8. Workstreams W1 to W7

Workstreams have no fixed stage numbers after Milestone 1 and W2a/Stage 3/Stage 4, except where one explicitly depends on another (section 1). Each has its own exit criteria.

Every workstream lists the same fields in the same order: **In plain words**, **Depends on**, **Not in scope**, **Build order**, **Done when**, then detail bullets. Build orders are numbered so a step can be cited as "W4 step 3"; the build playbook names the matching slice W4.3.

| Workstream | Starts after | Delivers | Files it reads or writes |
| --- | --- | --- | --- |
| W1 | Stage 2 and W2a. Panels that show an editor also need Stage 4 sessions. | Layout reader, panes, docks, command registry, palette, keymap | `layouts/*.json`, `keymap.json` |
| W1b | W1 | Layout maker | `layouts/*.json` |
| W2a | Stage 0 | Tokens, cascade layers, theme loader, editor styling probe | `themes/*.tokens.json`, `themes/bindings.json` |
| W2b | W2a | Native window materials | none |
| W2c | W2a, W1, W5; `data-style` also needs W3 | Free-form CSS file, style maker | `themes/free-form.css`, `themes/*.tokens.json` |
| W3 | Stage 3 expressions, W2a | Visual rules | `rules/*.toml` |
| W4 | W1 command registry, Stage 2 patches, Stage 3 typed queries | Extension runtime | `extensions/<id>/manifest.json` |
| W5 | Stage 2 patches and migrations, Stage 3 queries | `notes` CLI, context slices | `migrations/*.json`, `contexts/*.json` |
| W6 | Stage 4 sessions, W1 | Spatial canvas | `views/*.json` (`kind: "graph"`) |
| W7 | Stage 4 sessions, `7.6` | Co-editing | `yrs/`, `materializations/` |
| W8 | Stage 2, Stage 3, W1, W2a | Encyclopedia Library: reference works, search, suggestions, citations (D157) | none in the vault; `library/` in per-user app data |

### W1 — Workbench, layouts, and command palette

* **In plain words.** Replace the fixed three-panel host from Stage 2 with declared workspace layouts (`.notes-app/layouts/*.json`), splits, tabs, docks, a command palette, and a keymap (`keymap.json`).

* **Depends on.** Stage 2 (the fixed three-panel host and the `record` panel, D83) and W2a tokens. Panels that show an editor wait for Stage 4 sessions (`7.2`). The layout reader, fallback layout, pane host, docks, command registry, and palette do not (section 1).

* **Not in scope.** Automatic layout switching: a layout changes only when the user picks one. Property-based styling (W3). Extension panels (W4 reserves them).

* **Build order.**

  1. Core layout reader and fallback layout (D83, D124).
  2. Pane host and docks.
  3. Command registry and palette.
  4. Keymap evaluator (D120).
  5. Saved-view and tree/board hosts.
  6. Constructors (`5.9`).

  `W1b`, after step 6: the layout maker, as `docs/free-form-css.md` sections 4 and 8 describe it (D156).

* **Done when.** Deleting every `.notes-app/layouts/*.json` and `keymap.json` leaves a working app; any panel kind renders; `follow_focus` updates slave panels without stealing focus; keymap `when` precedence passes deterministic tests. `W1b`: the layout tests in `docs/free-form-css.md` section 9 pass.

* **Panel kinds and kind-specific descriptors (D31, D84, D88, D89, D124, D125).** Closed list: `editor`, `file_tree`, `record`, `list`, `table`, `board`, `tree`, `graph`, `diagnostics`, `conflicts`, and `canvas`. Layout leaf descriptors are discriminated by `kind` so panels only declare fields relevant to their binding model:

  * **Vault-global panels (`file_tree`, `diagnostics`, `conflicts`):** `{ "kind", "id"?, "name"? }`. They omit `source` and `scope` because their domain is the entire open vault (D89). `diagnostics` renders all active parse, schema, shape, storage, rule, and sync diagnostics across the vault (the built-in Problems surface; requires no `.notes-app/views/*.json` file, D25). `conflicts` renders unresolved catalog property/schema head conflicts (`4.2`, `4.3`), sync conflict copies (`4.7`), and dirty-session three-way compares (`7.6`).

  * **Session/target-bound panels (`editor`, `record`):** `{ "kind", "id"?, "name"?, "follow_focus"?: bool, "target"?: { "note": string, "scope"?: string } }`. They omit `source` and bind either via `follow_focus` (D88, default `true` for `record`, `false` for `editor`) or an explicit `target` note (and optional block `scope`).

  * **View panels (`list`, `table`, `board`, `tree`, `graph`):** `{ "kind", "id"?, "name"?, "source"?: ViewSource, "follow_focus"?: bool, ...kindOptions }`. `source` is required (`{ "view": "<id>" }` or `{ "folder" | "tag" | "schema" | "expression" | "focus" }`, D84), except that `tree` defaults `source` to `{ "focus": true }` when `follow_focus: true` is set (D90). For `tree` panels, `predicate` is required unless inherited from `source.view`, while `dir` (`"incoming" | "outgoing"`, default `"incoming"`) and `depth` (default predicate `max_depth` or `12`) are optional (D125).

  * **Canvas panels (`canvas`):** `{ "kind": "canvas", "id"?, "name"?, "view": string }` (`W6`).

  * **Optional `id` and `name` (D124).** Both are optional in authored `.notes-app/layouts/*.json`. When omitted, `name` defaults to the panel kind's built-in label (or the referenced saved view's `name`), and the layout loader synthesizes a deterministic `id` (`<layout-id>:<tree-path>:<kind>`) so `workspace-state.json` (D100) keeps a stable key across restarts.

* **Fallback layout (D83, D89, D124).** When `.notes-app/layouts/` has no valid layout file, the app builds an in-memory three-panel layout: `{ "kind": "file_tree" }` in the left dock, `{ "kind": "editor" }` in the center pane, and `{ "kind": "record", "follow_focus": true }` in the right dock. Deleting every layout file leaves a working app (D25).

* **Pane tree and docks.** A layout file declares a recursive `root` tree of `row` and `column` container nodes (`{ "type": "row" | "column", "weights"?: number[], "children": LayoutNode[] }`) terminating in leaf tab-group nodes (`{ "tabs": PanelDescriptor[] }`), alongside `left`, `right`, and `bottom` collapsible docks (`{ "tabs": PanelDescriptor[] }`). Active layout ID, open tabs, split weights, window geometry, zoom, and per-panel column/sort overrides (D100) live in device-local `workspace-state.json` (`4.1`), never in the synced layout file.

* **Reference note and `follow_focus` (D88).** A panel may set `follow_focus: true` (default `true` for `record`, `false` for `editor`, configurable on view panels) or pin a specific note path/ID. A `follow_focus` panel tracks the last-focused `editor` pane's note (and cursor block scope for `record`) without stealing keyboard focus.

* **Tree views (D90, D91, D125).** A `tree` panel uses its panel's reference note as root (D90), expands along `predicate` (required unless inherited from `source.view`) in direction `dir` (default `"incoming"`) up to `depth` hops (default predicate `max_depth` or `12`, D125). Cycles are broken at the first repeated ancestor with a cycle marker. A note reachable via multiple parents is rendered once at its shallowest depth, with an `"also under N"` badge listing the other parents (D91).

* **Command palette and keymap (D120).** Every action (navigation, pane management, property edits, task toggles, migrations, constructors, transfer, W4 extension commands) registers in a typed command registry with an ID, title, category, and `when` context expression. `.notes-app/keymap.json` binds key chords to command IDs with optional `when` clauses (D120):

  * **`when` grammar.** A clause is one or more atoms joined by `&&`. There is no `||` and there are no parentheses. An atom may start with `!` to negate it. The atoms are `panel:<kind>` (the focused panel has that kind), `selection` (the focused editor has a non-empty selection), `dirty` and `clean` (the focused note's session has or has no unsaved edits), and `schema:<schema-id>` (the schema is one of the schemas the focused note matches, D135). A binding with no `when` always applies. A clause with an unknown atom is skipped with a diagnostic that names the file and line.

  * Precedence for a matching chord: user `keymap.json` entries beat built-in defaults; more specific `when` clauses (more atoms) beat less specific ones; later entries in `keymap.json` win ties.

  * Binding a key to `null` or `"-command.id"` unbinds a built-in default.

* **Constructors (`5.9`).** Built in W1 once the command palette and editor slash-command trigger exist.

### W2 — Themes, semantic tokens, and native shell

* **In plain words.** Give the app a clean token-based visual system (`W2a`) that works identically across platforms and never breaks Live Preview heights, followed by optional native window materials (`W2b`).

* **Depends on.** `W2a` needs only Stage 0. `W2b` needs `W2a`. No editor panel is styled until the `W2a` probe has results (D102).

* **Not in scope.** Property-based coloring, badges, and highlights (W3).

* **Build order.**

  1. `W2a`: base token sheet and cascade layers.
  2. `W2a`: Live Preview height-invariance probe (D102). It comes before any editor styling.
  3. `W2a`: theme loader (`.notes-app/themes/*.tokens.json` and `bindings.json`).
  4. `W2a`: `@scope` / fallback isolation (D102).
  5. `W2b`: native window vibrancy/Mica/acrylic behind the opt-in token `--window-material` (D154), with contrast and reduced-transparency fallbacks.
  6. `W2c`: the free-form CSS file (`docs/free-form-css.md` section 22), then the style maker (sections 5 to 8), D156.

* **Done when.** `W2a`: switching themes changes colors and typography without shifting any line height in Live Preview (D23, D102); WebKitGTK isolation passes. `W2b`: every `--window-material` value gives its material or `none` as D154 states, and native materials degrade cleanly when unsupported or when reduced transparency is enabled. `W2c`: the tests in `docs/free-form-css.md` sections 9 and 23 pass.

* **Three-layer cascade (`W2a`, D113).**

  1. **Base tokens** (shipped defaults): spacing, typography metrics, semantic surface/ink/accent/status tokens, and editor line-height variables.

  2. **Theme tokens** (`.notes-app/themes/<id>.tokens.json`, selected via `.notes-app/themes/bindings.json` or device-local override): overrides surface, ink, border, and accent tokens.

  3. **Visual rules** (`.notes-app/rules/*.toml`, `W3`): per-item custom properties (`--rule-<token>`, one for each token a rule sets in W3, such as `--rule-accent` or `--rule-surface`) scoped to individual notes, rows, cards, or blocks, plus the item's `data-style` tags (D155).

* **Live Preview typography invariant (D23, D102).** Theme tokens may adjust font family, base size, and colors, but inline syntax markers (`**`, `#`, `[[`) and active-line vs inactive-line states never change line height, vertical padding, or glyph metrics. The `W2a` probe verifies zero line-height delta across cursor movement on macOS, Windows, and Linux (D107).

* **CSS isolation (D102).** Scoped styles (view blocks, canvas cards, extension widgets) use CSS `@scope` where supported and deterministic `[data-scope-id]` attribute selectors as fallback on WebKitGTK versions lacking `@scope`.

* **Native shell (`W2b`).** Native window materials (macOS NSVisualEffectView vibrancy, Windows Mica/Acrylic) apply only to chrome surfaces (sidebar, titlebar, docks) when the active theme sets `--window-material` to a value other than `none` (D154) and OS reduced-transparency is off. Editor and reading surfaces always keep an opaque or high-contrast backing (`>= 4.5:1` WCAG AA contrast check).

### W3 — Visual rules and semantic styling

* **In plain words.** Let users color-code, badge, and highlight notes, blocks, table rows, board cards, and canvas nodes based on their effective properties and diagnostics, without hardcoding domain names.

* **Depends on.** Stage 3 expressions (the `when` compiler reuses them) and W2a tokens.

* **Not in scope.** Arbitrary CSS or script in a rule. A rule emits typed style descriptors mapped to `--rule-<token>` variables, plus the `data-style` tags of `style_tag` (D155), and nothing else.

* **Build order.**

  1. TOML `[[style]]` parser and `when` compiler (reusing Stage 3 expressions).
  2. Scope evaluator.
  3. CSS custom property emitter.
  4. Rule diagnostics.

* **Done when.** Rules apply to views, file tree items, canvas nodes, and editor blocks; invalid rules emit file-line diagnostics and never crash rendering; `style_tag` values reach `data-style` as D155 states.

* **Spec (`.notes-app/rules/*.toml`).** Alongside `[[derive]]` (`6.2`), rule files declare `[[style]]` entries:

  * `id`: unique rule identifier.

  * `target`: `"note" | "block" | "row" | "card" | "node"`.

  * `when`: Stage 3 boolean expression (`6`) evaluated against the target's effective properties and metrics.

  * `set`: map of allowed visual tokens (`accent`, `surface`, `ink`, `border`, `badge_text`, `badge_icon`, `opacity`, `strikethrough`, `style_tag`). `style_tag` is a name or an array of names for the free-form CSS file to select (D155). Arbitrary raw CSS injection is not allowed.

* **Evaluation and precedence.** Rules evaluate in declared order across sorted rule files; later matching rules override individual tokens set by earlier rules, except `style_tag`, which accumulates (D155). Output is emitted as typed style descriptors mapped to CSS custom properties named `--rule-<token>`, with underscores written as hyphens (`--rule-accent`, `--rule-badge-text`).

### W4 — Safe WASM extensions

* **In plain words.** Run user-installed extensions in a capability-restricted WebAssembly sandbox with strict CPU, memory, and I/O limits so an extension can add commands, importers, or exporters without corrupting the vault or stalling the UI. Custom view renderers are reserved and are not built (D128).

* **Depends on.** The W1 command registry (`register_command`), Stage 2 patches (`5.5`, `propose_patches`), Stage 3 typed queries (`read_index`), and `4.6` transfer (importers and exporters).

* **Not in scope.** Raw filesystem, SQL, network, environment, or DOM access for extensions. Custom view renderers and any extension UI beyond commands, importers, and exporters. A marketplace or hosted distribution. Capability approval prompts: a capability is granted by being declared in the manifest, and the extension itself runs only after the user enables it (D128).

* **Build order.**

  1. Manifest parser, its diagnostics, and the fixture catalog (D128). No Wasmtime yet.
  2. Wasmtime runtime wrapper: ABI v1, a fresh `Store` per invocation, fuel, memory, and wall-clock limits (D123, D128).
  3. The `notes_host.request` import and its capability gates.
  4. Entrypoint kinds: `command`, `importer`, `exporter`.
  5. Device-local enable state, extension diagnostics, and the misbehavior tests.

* **Done when.** A runaway extension is killed by fuel or wall-clock timeout without leaking memory or hanging the UI; an extension without a declared capability is denied at load/call time; every case in the fixture catalog (below) passes.

* **Manifest (D128).** `.notes-app/extensions/<id>/manifest.json` is one JSON object. Any key not listed here is rejected, so a typo cannot silently grant or drop something. A manifest that fails a rule disables that extension only; other extensions and the app are unaffected.

| Field | Type | Required | Rule |
| --- | --- | --- | --- |
| `manifest_version` | integer | yes | Must be `1`. |
| `id` | string | yes | Matches `^[a-z][a-z0-9-]{0,47}$` and equals the extension's folder name. |
| `name` | string | yes | Display name, 1 to 80 characters. |
| `version` | string | yes | Free text shown in the UI. The app never compares versions. |
| `module` | string | yes | Path of the WASM file relative to the extension folder. It must end in `.wasm`, must not be absolute or contain `..`, and must not resolve through a symlink. |
| `capabilities` | string[] | yes | Unique names from the closed list below. May be empty. |
| `entrypoints` | object[] | yes | Entrypoints, see the next table. May be empty. |
| `limits` | object | no | `{ "memory_mib"?: 1 to 32, "fuel"?: 1 to 5000000, "timeout_ms"?: 1 to 250 }`. It can lower the defaults (D123) and never raise them. |

Each entry of `entrypoints` is an object with these keys:

| Field | Type | Required | Rule |
| --- | --- | --- | --- |
| `name` | string | yes | Unique within the extension and matches `^[a-z][a-z0-9_]{0,47}$`. It is the `entrypoint` value of `extension.invoke`. |
| `kind` | string | yes | `command`, `importer`, or `exporter`. `view` is reserved and rejected. |
| `title` | string | yes | 1 to 80 characters, shown in the palette or the transfer menu. |
| `export` | string | no | Name of the WASM function export to call. Defaults to `name`. |
| `category` | string | no | `command` only. The palette group. |
| `when` | string | no | `command` only. A `when` clause in the D120 grammar. |
| `accepts` | string[] | importer: yes | Lowercase file extensions without a dot, at least one, for example `["txt"]`. The host offers an importer only files with those extensions whose contents are valid UTF-8. |
| `produces` | string | exporter: yes | One lowercase file extension without a dot. |

The closed capability list, and what each one allows:

| Capability | Allows |
| --- | --- |
| `read_notes` | Host request `note.read`: the Markdown text and block spans of one note. |
| `read_index` | Host request `query.run`: a typed view spec (`6.3`) or a saved view ID, never SQL. |
| `propose_patches` | A `command` result may carry `patches` (`5.5`). Extensions never write to disk or SQLite. |
| `register_command` | Declare entrypoints of kind `command`. Each is registered in the W1 registry as `ext.<id>.<name>`. |
| `register_importer` | Declare entrypoints of kind `importer` (`4.6`). |
| `register_exporter` | Declare entrypoints of kind `exporter` (`4.6`). |

* **Calling convention, ABI v1 (D128).** The module is a core WebAssembly module: no component model and no WASI. It exports `memory`, `alloc(len: i32) -> i32`, and one function per declared entrypoint with the signature `(ptr: i32, len: i32) -> i64`. To invoke an entrypoint the host creates a fresh `Store` (D123), calls `alloc(len)`, writes the UTF-8 JSON payload at the returned pointer, and calls the export. The return value packs the result's location as `(result_ptr << 32) | result_len`, and `0` means the empty result `{}`. The only import a module may declare is `notes_host.request(ptr: i32, len: i32) -> i64`. It takes a UTF-8 JSON request and returns a packed pointer to a UTF-8 JSON response that the host writes into guest memory through `alloc`. Payload, request, response, and result are each capped at 1 MiB. The wall-clock watchdog keeps running while the guest waits on a host request.

* **Host requests.** A request is `{ "op": "<name>", ... }`. A denied or malformed request returns `{ "error": { "code": "<diagnostic code>", "message": "<text>" } }` and records the diagnostic. It does not trap.

  * `{ "op": "note.read", "note": "<vault-relative path or note entity ID>" }` needs `read_notes`. It returns `{ "revision": "<rev>", "markdown": "<text>", "blocks": [ { "block_id": "<canonical id>", "start": <UTF-8 byte offset>, "end": <UTF-8 byte offset> } ] }`. The `revision` is the value a patch passes as `expected_rev`.

  * `{ "op": "query.run", "spec": <view spec or { "view": "<id>" }>, "limit"?: <1 to 1000, default 1000> }` needs `read_index`. It returns `{ "rows": [...] }`, the same typed rows a saved view returns (`6.3`).

* **Payload and result by kind.** The result is validated before anything is used. A result that is not valid UTF-8 JSON, points outside `memory`, exceeds 1 MiB, or has the wrong shape is `extension.bad_result`, and nothing from that invocation is applied.

| Kind | Payload | Result |
| --- | --- | --- |
| `command` | `{ "note"?: "<entity ID of the note that has focus>" }` | `{ "message"?: "<text>", "patches"?: [ { "note_id", "expected_rev", "ops": [...] } ] }`. Each patch is a `note.patch` request body (`5.5`). Patches are shown for confirmation and run only through `note.patch`, so a stale revision is a conflict and never an overwrite. `patches` without `propose_patches` is `extension.capability_denied`. |
| `importer` | `{ "name": "<file name>", "text": "<file contents>" }` | `{ "notes": [ { "path": "<vault-relative .md path>", "markdown": "<text>" } ] }`. A path must not be absolute, contain `..`, or point into `.notes-app/` or `.obsidian/`. The host lists the paths for confirmation, then creates the files with the `4.6` collision rule: never overwrite, suffix on collision. |
| `exporter` | `{ "note": "<note entity ID>" }` | `{ "files": [ { "name": "<file name>", "text": "<text>" } ] }`. The host writes them to a folder the user picks, never into the vault. An exporter reads the note itself through `note.read`. |

* **Diagnostics (D128).** Extension diagnostics use the codes below and appear in the W1 `diagnostics` panel against the extension's ID. When several load rules fail, the code reported is the first row that applies, so a fixture has exactly one expected code. A file that is not a JSON object has no readable version and reports `extension.manifest_invalid`.

| Code | When |
| --- | --- |
| `extension.manifest_version` | `manifest_version` is missing or is not `1`. |
| `extension.manifest_invalid` | The file is not a JSON object, a required field is missing or has the wrong type, a key is unknown, a string breaks its pattern or length, an entrypoint `name` is duplicated, or a `limits` value is out of range. |
| `extension.id_mismatch` | `id` differs from the folder name. |
| `extension.bad_module_path` | `module` is absolute, contains `..`, does not end in `.wasm`, is missing on disk, or resolves through a symlink. |
| `extension.unknown_capability` | A capability name is outside the closed list. |
| `extension.unsupported_kind` | An entrypoint `kind` is `view` or any other unlisted value. |
| `extension.kind_without_capability` | An entrypoint kind lacks its `register_*` capability. |
| `extension.bad_module` | The module is not valid WASM, imports anything but `notes_host.request`, lacks `memory` or `alloc`, or lacks a declared export with the right signature. |
| `extension.memory` | The module's initial memory exceeds the cap at instantiation, or an invocation exhausted memory (D123). |
| `extension.fuel` | An invocation ran out of fuel (D123). |
| `extension.timeout` | An invocation hit the wall-clock watchdog (D123). |
| `extension.trap` | Any other trap during an invocation. |
| `extension.capability_denied` | A host request or a result field needs a capability the manifest does not declare. |
| `extension.bad_request` | A host request has an unknown `op` or is malformed. |
| `extension.bad_result` | The result is invalid, as described above. |

* **Enable state (D128).** An extension found in `.notes-app/extensions/` never runs until the user enables it on this device. The enabled set is stored in `<app-data>/vaults/<vault_id>/extensions-enabled.json`, outside the vault, so a synced or imported vault cannot start code on a device that did not choose it. Disabling or removing an extension drops its registered commands at once.

* **Fixture catalog (D128, D117).** The crate that owns the manifest parser keeps its fixtures in `fixtures/extensions/` in its test tree: one folder per case, `fixtures/extensions/<case-id>/manifest.json`, and one file `fixtures/extensions/catalog.json`: `[ { "case": "<case-id>", "expect": "ok" | "<diagnostic code>", "invoke"?: { "entrypoint": "<name>", "payload": {} }, "note": "<one line>" } ]`. A case that needs a module commits `module.wat` and no binary: the test copies the case folder to a temporary directory, compiles the text with the `wat` crate, and writes the result as the file the manifest names. The test fails if a case folder is not in the catalog, a listed case has no folder, or the reported code differs from `expect`. An `invoke` entry runs the entrypoint after a clean load. The catalog holds at least these cases:

| Case id | Expect |
| --- | --- |
| `minimal` | `ok` |
| `all-kinds` | `ok` |
| `version-2` | `extension.manifest_version` |
| `not-an-object` | `extension.manifest_invalid` |
| `unknown-key` | `extension.manifest_invalid` |
| `bad-id-pattern` | `extension.manifest_invalid` |
| `duplicate-entrypoint-name` | `extension.manifest_invalid` |
| `limit-above-default` | `extension.manifest_invalid` |
| `id-differs-from-folder` | `extension.id_mismatch` |
| `module-parent-path` | `extension.bad_module_path` |
| `module-absolute` | `extension.bad_module_path` |
| `module-not-wasm-name` | `extension.bad_module_path` |
| `unknown-capability` | `extension.unknown_capability` |
| `view-kind` | `extension.unsupported_kind` |
| `command-without-capability` | `extension.kind_without_capability` |
| `wasi-import` | `extension.bad_module` |
| `unknown-import` | `extension.bad_module` |
| `missing-export` | `extension.bad_module` |
| `memory-above-cap` | `extension.memory` |
| `runaway-loop` | `extension.fuel` |
| `read-without-capability` | `extension.capability_denied` |

* **Sandbox isolation (D123).**

  * Executed via Wasmtime with no WASI filesystem, network, or environment access.

  * Every invocation allocates a fresh Wasmtime `Store` with bounded linear memory (default 32 MiB) and fuel cap (default 5,000,000 instructions, plus a 250 ms wall-clock watchdog) and explicitly drops the `Store` immediately upon completion, trap, timeout, or fuel exhaustion so memory and table state never leak across calls.

  * Extensions never inject arbitrary DOM or CSS into the main webview. Custom view renderers are reserved (D128); when a decision specifies them, their output will be a declarative component tree (text, badges, tables, links, action buttons) rendered by the host.

### W5 — Headless CLI and migrations

* **In plain words.** Ship a standalone `notes` command-line binary that shares the exact same Rust core as the desktop app so scripts, CI pipelines, and power users can validate vaults, query views, patch properties, run migrations, and create backups.

* **Depends on.** Stage 2 patching and migrations (`5.5`, `5.8`) and Stage 3 typed queries. The CLI links the same core crate as the desktop app.

* **Not in scope.** A validation, query, or patch path of its own: the CLI calls the core and adds none. A graphical interface.

* **Build order.**

  1. `notes` CLI crate linked to core.
  2. Subcommands: `validate`, `query`, `patch`, `migrate`, `index`, `transfer`, `catalog`, `doctor`.
  3. JSON output mode.
  4. Migration runner (`5.8`).
  5. `notes context` last (D127).

* **Done when.** Every CLI subcommand produces identical validation, query, and patch results to the desktop app; `notes migrate` runs dry-run and journaled execution; exit codes match specification; `notes context` prints identical bytes on repeated runs and is never cut inside a note header or a block.

* **Subcommands.**

  * `notes index rebuild | status`: rebuild or inspect the derived SQLite index outside the vault.

  * `notes validate [--json]`: run Comrak parse, schema validation, shape checks, predicate graph checks, and storage-authority checks across the vault.

  * `notes query <view-id> | --expr "<expr>" [--json]`: run a saved view or typed expression against the index.

  * `notes patch <note-path> --scope <id> --key <k> --value <v> --rev <rev> [--replace <old>]`: apply a revision-checked property or task patch (`5.5`, D63). It refuses a note that has an unsaved draft on this device (D148).

  * `notes migrate <migration-id> [--apply] [--json]`: plan (default dry-run) or execute a declared migration (`5.8`).

  * `notes transfer import | export | backup`: run safe import, Obsidian export, or BLAKE3-verified workspace backup (`4.6`).

  * `notes catalog checkpoint | conflicts | devices`: inspect or checkpoint the catalog (`4.2`–`4.4`).

  * `notes doctor`: verify the SQLite version rule (D45), index/draft location rules (D50), sync roots, and file encodings.

  * `notes context <context-id> <note-path> [--json]`: compile a declared context slice (D127, below).

* **Exit codes.** `0` on success (no errors), `1` on invalid input, I/O failure, validation errors (when `--strict` is passed), or a note with an unsaved draft (D148), `2` on revision conflict or partial migration (`5.8`).

* **Coordination with desktop app.** The CLI never takes the index writer lock. It reads the index through the read-only connection and writes only Markdown and catalog events, using the same revision-checked atomic write and write tokens (`4.7`) as the app, and the note lock and counter lock of D151. A patch to a clean open note reloads in the desktop session (`7.6`). A patch to a note with an unsaved draft is refused with `note_has_unsaved_draft` and exit code `1`, and the file is untouched (D148). A stale `--rev` is a revision conflict and exits `2`.

* **Context slices (D127).** A context slice is a bounded, read-only packet of text about one note and its neighborhood, meant for scripts and for models with a small context window. `.notes-app/contexts/<id>.json` declares `id`, `name`, `hops`, `include`, `max_chars`, and `format`:

  * `hops` is an ordered list of `{ "predicate": "<id>", "dir": "incoming" | "outgoing", "depth": n }`. Each hop follows a declared predicate (6.1), and `depth` cannot exceed that predicate's `max_depth`.

  * `include` has `fields` (the same entries a saved view's `fields` accepts, 6.3) and `blocks` (block kinds whose text is included, such as `heading` or `task`).

  * `max_chars` is a hard limit on the output, counted in characters because tokenizers differ. `format` is `json` or `markdown`.

  * The start note is an argument. The packet lists the start note first, then the notes each hop reaches, in hop order, nearest first and then by path. Every note shows its path, the declared fields, and the text of the declared block kinds. The ordering is stable, so two runs on the same index print identical bytes.

  * The packet is built from units, in order: for each note, one header unit (its path and declared fields), then one unit per included block, in document order. A unit is never cut, so markdown and JSON output are always well-formed.

  * `max_chars` counts the whole output. Units are written while they fit, and the packet stops at the first one that does not. It never skips ahead to a smaller unit, so the output is always an unbroken prefix.

  * Space for the marker is reserved before the first unit, sized for the largest counts it could show, so it always fits. When something was left out, the packet says how much: in markdown it ends with `[cut: N notes and M blocks left out]`, and in JSON it has `"left_out": { "notes": N, "blocks": M }`. A note whose header is not written counts as one note left out. A note whose header is written counts only its missing blocks.

  * The start note is never dropped: its header is written, then as many of its blocks as fit. If the output with only the start note's header and the reserved marker would pass `max_chars`, nothing is printed but an error: `context_limit_too_small`, with the number of characters needed. The CLI exits with `1`, and `context.compile` returns the same code.

  * The command reads the index through the read-only connection, so the desktop app may be closed, and it never writes. A missing start note, an unknown context ID, or an invalid spec exits with `1`. Typed requests from the app use the same core call (`context.compile`).

### W6 — Spatial canvas

* **In plain words.** Let users arrange notes, blocks, and live views on an infinite 2D canvas where drawing an arrow between cards writes a declared predicate edge back to the source note.

* **Depends on.** Stage 4 sessions (cards edit live, `7.2`), W1 (the `canvas` panel kind), and Stage 3 predicates (`6.1`) for edges.

* **Not in scope.** A canvas that needs WebGPU to work: the Canvas2D/DOM fallback is required.

* **Build order.**

  1. Canvas data model and `.notes-app/views/*.json` (`kind: "graph"` / canvas layout persistence).
  2. Viewport-culled card host bound to Stage 4 sessions.
  3. Edge layer with `on_connect` write-back (`6.3`, D56).
  4. Optional WebGPU edge/minimap renderer.

* **Done when.** Cards edit live via shared note sessions (`7.2`); connecting two cards writes the predicate property through the revision-checked patch path; 2,000 nodes pan and zoom smoothly with Canvas2D/DOM fallback when WebGPU is unavailable.

* **Storage and interoperability.** Spatial layouts save as `.notes-app/views/<id>.json` (`kind: "graph"` with `positions` map keyed by canonical note/block ID so renames never break node coordinates) and can import/export Obsidian `.canvas` JSON (`4.6`).

* **Cards and live editing.** Text cards store inline Markdown in the canvas view; note and block cards bind directly to the target note's Stage 4 session (`7.2`) using the cycle guard (`7.3`, `7.4`). A card mounts an editor only while it has focus (pointer-down or keyboard focus) and shows static output otherwise, flushing and tearing the editor down on blur (D7). Viewport culling still decides which cards are drawn at all.

* **Edges and write-back (D56, D63).** Edges project live from declared predicates (`6.1`). Dragging a connector between cards invokes `on_connect` (`6.3`), checking `domain`, `range`, and `cardinality` (D63) before patching.

* **Rendering (`Invariant 8`).** Viewport culling mounts only visible cards. WebGPU accelerates large edge graphs and grid/minimap rendering when available, falling back seamlessly to Canvas2D + HTML cards.

### W7 — Real-time collaboration

* **In plain words.** Allow multiple peers to co-edit notes simultaneously using Yrs CRDTs synced via append-only update logs in `.notes-app/yrs/`, with a single elected writer materializing changes back to portable Markdown.

* **Depends on.** Stage 4 sessions (`7.2`) and the external-change and undo rules (`7.6`, D98).

* **Not in scope.** Collaboration on a vault or folder that has not opted in. Any second Markdown writer: only the lease holder materializes.

* **Build order.**

  1. Yrs document binding to Stage 4 sessions (`7.2`).
  2. Append-only `.notes-app/yrs/<note-entity-id>/<device-id>/` log writer and reader.
  3. Lease-based single-writer Markdown materializer with write tokens.
  4. Bounded backoff retry (D118).
  5. Undo coordination (D108).
  6. Conflict recovery (`7.6`).

* **Done when.** Two concurrent editors converge on the exact same Markdown bytes without double-materialization loops; an external non-Yrs edit surfaces in the three-way compare; transient sync failures back off cleanly and recover.

* **Transport and logs.** Each collaborative note maintains a Yrs document whose updates append to per-device segment logs in `.notes-app/yrs/<note-entity-id>/<device-id>/` (following the same single-writer segment model as `4.2`, and the same fallback to one file per event while D40 is proposed). Collaboration is opt-in per vault or folder.

* **Single-writer materialization.** To avoid two peers writing the `.md` file simultaneously, peers coordinate via a short-lived lease marker in `.notes-app/materializations/<note-entity-id>.json`. The lease holder materializes the converged Yrs text to `.md` using a write token (`4.7`) so watchers ignore the self-write. If the `.md` file on disk changed externally without a matching materialization marker, materialization pauses and opens the three-way compare (`7.6`).

* **Session integration (`7.2`, `7.6`).** Local CodeMirror ChangeSets encode into Yrs transactions; remote Yrs updates apply to CodeMirror with `addToHistory: false` and a remote-origin annotation so they are never echoed back.

* **Sync retry and backoff (D118).** When reading incomplete Yrs segments, waiting on a lease, or retrying after a transient transport/filesystem error, the sync loop uses bounded exponential backoff with jitter: **250 ms** initial delay, **2x** multiplier, **30 s** maximum cap, and **±20% jitter**. Receiving a peer update, lease release, or successful write resets the delay to zero immediately. A manual **"Retry sync"** action in the status bar cancels any active backoff timer and triggers an immediate pass.

* **Undo with collaboration on (D108).** When collaboration is active on a note, `Cmd+Z` uses Yrs's `UndoManager` scoped to the local client's origin for text edits (undoing only the local user's changes without reverting remote peers' work) paired with the catalog event undo rules of `7.6` (D98) for app-stored properties.

### W8 — Encyclopedia Library

* **In plain words.** Add encyclopedias and other reference works to a library outside the vault, search them all at once, see the articles that match the note being written, read them in a pane, and cite them with ordinary Markdown links.

* **Depends on.** Stage 2 (properties, `aliases`), Stage 3 (typed APIs), W1 (panels and the palette), W2a (tokens for the reader). Stage 4 is not required.

* **Not in scope.** Web search or downloading works; editing source works; PDF import; any hosted service. ZIM import waits for its reader spike, and semantic matching is optional (L4).

* **Build order.** The stages L0 to L4 of `docs/encyclopedia-library.md` section 11.

* **Done when.** The exit criteria of each stage in `docs/encyclopedia-library.md` section 11 hold, and the tests of its section 12 pass.

* **Specification.** `docs/encyclopedia-library.md` is the binding companion spec (D157).

## 9. Interfaces and data flow

Every boundary between the Rust core and the TypeScript/SolidJS renderer (or CLI / WASM host) uses typed, versioned request/response structs.

```text
+---------------------------------------------------------------------------+
|                         Renderer (SolidJS + CodeMirror 6)                 |
|  - Sends typed commands (never SQL, never raw formula strings to execute) |
|  - Converts UTF-16 <-> UTF-8 exclusively via SourceOffsetMap              |
|  - Renders Live Preview via @lezer/markdown (presentation only)           |
+-------------------------------------+-------------------------------------+
                                      | Typed Tauri IPC / Events
+-------------------------------------v-------------------------------------+
|                               Rust Core                                   |
|  - Comrak parser (authoritative AST, scopes, byte spans)                  |
|  - SourceOffsetMap (per-revision UTF-8 <-> UTF-16 + line terminators)     |
|  - Catalog engine (append-only NDJSON, checkpoints, vector clocks)         |
|  - Schema & Predicate validator + Expression evaluator (Rust, D3, D137)   |
|  - Lossless YAML/Markdown patcher + Write-token & Journal manager         |
|  - Wasmtime sandbox (fresh Store per call, fuel/memory/time capped, D123) |
+-------------------+-----------------------------------+-------------------+
                    |                                   |
        +-----------v-----------+           +-----------v-----------+
        |   Vault Filesystem    |           |  Per-User App Data    |
        |  - *.md (portable)    |           |  - index.sqlite (WAL) |
        |  - .notes-app/*       |           |  - drafts.sqlite      |
        |  - .obsidian/* (RO)   |           |  - device.json        |
        +-----------------------+           +-----------------------+
```

### Core Host API contracts

| Command / Event | Direction | Key fields | Rules |
| --- | --- | --- | --- |
| `vault.open` | UI → Core | `path` | Checks SQLite version (D45), `vault.json` (D67, D77), sync roots (D50), and fallback mode (D66, D69). |
| `note.get_effective_properties` | UI → Core | `entity_id`, `scope_id` | Returns `properties[]` with `value`, `type`, `source`, `axis` (`structural`), `depth`, `origin`, `span`, `diagnostics`, and `app_revision`. |
| `note.patch` | UI → Core | `note_id`, `expected_rev`, `ops[]` | Revision-checked Markdown patch (`5.5`). Returns `new_rev` + new `SourceOffsetMap` or `RevisionConflict`. |
| `catalog.set_property` | UI → Core | `entity_id`, `key`, `value \| unset \| remove`, `heads[]` | App-only property write (`4.3`, D17). Rejects head mismatch with `HeadConflict`. |
| `property.move_value` | UI → Core | `note_id`, `from_scope`, `to_scope`, `from_storage`, `to_storage`, `key`, `revs` | Same-note journaled move (`5.1`, D52, D62). Rejects `cross_note_move`. |
| `block.move` / `block.extract_to_note` | UI → Core | `source_block_id`, `target`, `revs`, `carry_over[]` | Journaled move with anchor & referrer healing (`5.7`, `5.9`, D80). |
| `session.apply_changeset` | UI → Core | `session_id`, `base_rev`, `changeset` | Translates via `SourceOffsetMap`, updates `LiveDoc`, emits `LiveDocRanges` event. |
| `query.subscribe` / `query.delta` | Bidirectional | `sub_id`, `view_spec \| view_id`, `params` | Live typed query subscription; never accepts SQL or raw formula execution (D3). |
| `context.compile` | UI / CLI → Core | `context_id`, `note_id` | Compiles a context slice packet: read-only, deterministic, cut at `max_chars` (`W5`, D127). |
| `extension.invoke` | Core → WASM | `ext_id`, `entrypoint` (a manifest entrypoint `name`), `payload` | Creates fresh Wasmtime `Store`, calls that entrypoint's export (ABI v1, D128), enforces fuel/memory/timeout, drops `Store` on exit (D123). |

## 10. Test plan

Every stage and workstream ships with automated tests grouped by invariant. Differential and oracle tests run in CI on every commit.

| Test group | Stage / WS | What it proves |
| --- | --- | --- |
| **Baseline & SQLite safety** | Stage 0 | Writer thread serialization; parallel parse determinism; startup accepts only 3.51.3 and later 3.51 releases and 3.53.0 and later, and rejects everything else, including every 3.52 release (D45); index/drafts refuse paths inside vault (D50); read-only fallback stays live on watcher events (D66, D69). |
| **Transfer and safety** | Stage 1 | Import never modifies source (`4.6`), verifies BLAKE3, preserves `.obsidian/` byte-for-byte, skips symlinks, renames collisions; export omits `.notes-app/`; backup/restore detects device restore and mints new device ID (`4.2`). |
| **Identity and catalog** | Stage 1 | Block IDs survive edits, renames, and index deletion (D1); segment truncation/corrupt trailing line halts cleanly with `sync incomplete` (`4.2`); checkpoint pruning waits for all non-retired `device.ack`s (`4.4`); retired device returning re-emits anchored `identity.mint`/`alias.add` batch (D119). |
| **Eviction & conflict copies** | Stage 1 | Dataless/placeholder files hydrate on demand with bounded concurrency and never trigger deletion (D47); conflict copy patterns (D51) flag probable copies without auto-merging. |
| **Metadata and schema** | Stage 2 | Frontmatter, `key:: value`, and inline spans extract with exact byte spans (`5.1`); heading-adjacent `key:: value` paragraph with 0 or 1 blank line attaches to heading (D121); duplicate keys block inheritance (D12); `!unset` stops inheritance (D28); each `merge` mode equals its Appendix A view, including a conflicted scope that contributes nothing and an `!unset` that ends the walk (D103); cross-store (`markdown` + `catalog`) value raises conflict (D32); non-representable scope/placement is rejected (D70); unsupported JSON Schema keywords emit single info diagnostic (D122). |
| **Offsets and patching** | Stage 2 | `SourceOffsetMap` round-trips UTF-8/UTF-16 across LF, CRLF, lone CR, mixed endings, emoji, and BOM (`5.4`); no-op patch is byte-identical; value patch preserves YAML comments, quotes, key order, and tags (D46); stale revision rejects with zero writes. |
| **Block moves & extraction** | Stage 2 / W1 | `Make portable` derives deterministic 8-char base32 anchor (`5.6`); cross-note block move heals referrers and recovers cleanly from simulated crash at every journal step (`5.7`); `extract_to_note` preserves catalog `block_id`s and shifts heading levels (`5.9`, D80). |
| **Formulas & oracle parity** | Stage 3 | Expression parser rejects raw SQL and enforces byte/AST/depth/10k-row limits (`6`); `cache_effective_properties`, `cache_block_ancestry` (oracle `scope_ancestry`), `cache_relation_closure`, `cache_promoted_edges`, and `note_fts` each equal their oracle, and `file_effective_properties` and `note_link_metrics` (including promoted edges in `in_degree`, D39) match their Appendix A views (D42, D104, D126) across randomized edit sequences; `nearest` skips seed defaults (D71) and detects equidistant conflicts (D60). |
| **Editor & live mirrors** | Stage 4 | Spike gate (`7.1`) passes per platform (D107); two views of one note converge; nested cross-note block embed saves only target note (`7.2`, `7.3`); slice split rejected via WASM Comrak (D16); cycle placeholder stops recursive embed (`7.4`); `Cmd+Z` undoes mixed Markdown + catalog steps in order and skips stale catalog heads (`7.6`, D98). |
| **Workbench, themes & rules** | W1, W2, W3 | Deleting all `.notes-app/layouts/*.json` and `keymap.json` leaves working fallback app (D25, D89, D124); recursive `row`/`column` split trees, kind-specific panel descriptors (D124), and `tree` defaults (`dir = "incoming"`, `depth = predicate.max_depth ?? 12`, D125) parse and synthesize deterministic IDs; keymap `when` specificity & user-override precedence (D120); Live Preview line heights invariant across themes and cursor movement (D23, D102); `--window-material` gives the stated material or `none` for each value, for a material the OS lacks, for an unknown value (with an info diagnostic), and with reduced transparency on (D154); `[[style]]` rules emit bounded CSS variables (`W3`); `style_tag` accumulates across matching rules, drops names that fail the pattern with a warning, keeps at most 8 tags, and emits `data-style` only when there is one (D155). |
| **Free-form CSS and makers (D156)** | W1b, W2c | The tests in `docs/free-form-css.md` sections 9 and 23: protected rules beat `!important`, blocked at-rules and addresses are dropped with their codes, a refused version keeps the previous one, the switch is per device and off by default, and no maker rewrites text it did not write. |
| **Reported gaps (D129–D146)** | Stages 1–4, W1 | A note deleted and recreated keeps its old app values with the orphan, and a rename onto a taken path changes nothing (D129); setting a block app value mints an ID, and no value follows identical text (D130); an incomplete block move can be finished or dismissed without deleting text (D131); no request carries formula text, and a view block is requested by the core's ordinal (D132, D146); an app-value write updates a live view in the same tick (D133); one row over its limit gives a `null` cell while the other rows render (D134); a note matching two schemas satisfies both `schema:` atoms (D135); `in_degree` equals the Appendix A view and ignores virtual rows (D136); a vault with a retirement rejects a checkpoint that does not list it unless only that checkpoint holds pruned values it may hold, and incomparable checkpoints never prune (D138, D139, D152); orphan reviews survive a restart and a dismissal holds until the candidates change (D140); a rename interrupted at each journal step ends with the same catalog whether it finishes in a session or at open (D141); a property added to a block that ends in `^id` leaves the anchor last (D142). |
| **Reported gaps, round 2 (D147–D151)** | Stages 1–4, W5, W6 | Undo of a first app-value write appends `remove` and an inherited value still shows (D147); `notes patch` on a note with a draft exits `1` with `note_has_unsaved_draft`, and a lock file is never created (D148); a save during the initial index of 10,000 notes returns before indexing ends (D149); completing `[[` inside a field ranks by that field's keys, and an alias collision label lists the candidate's own keys (D150); a canvas card mounts an editor only on focus (D7); two `notes patch` processes on one note leave exactly one success and one exit `2`, with no lock file created (D151). |
| **Reported gaps, round 3 (D153–D154)** | Stage 3, W2b | A schema `formula` field and a typed value for the same key give the typed value on the note itself and through `nearest` on a linked note, the formula is not evaluated, and an info diagnostic names the field; a `null` formula leaves the seed default; a rule and a formula that disagree give no effective value (D153). `--window-material` values `none`, `auto`, `vibrancy`, `mica`, and `acrylic` resolve per platform, and an unavailable or unknown value resolves to `none` (D154). |
| **Sandbox, CLI & collab** | W4, W5, W6, W7 | Wasmtime `Store` drops cleanly after fuel/memory/timeout trap with zero memory growth across 1,000 invocations (D123); every case in the extension fixture catalog reports its expected code (D128); CLI exit codes (`0`/`1`/`2`) and dry-run migrations (`W5`); `notes context` output is byte-identical across runs, follows the hop and depth limits, cuts between blocks and never inside one, ends with the left-out marker when `max_chars` cuts it, and fails with `context_limit_too_small` when the start note's header does not fit (D127); Yrs two-peer convergence, single-writer lease materialization, and bounded exponential backoff (`W7`, D118). |
| **Encyclopedia Library (D157)** | W8 | The tests in `docs/encyclopedia-library.md` section 12: article counts match the source, hostile archives are refused or neutralized, an interrupted index resumes, search works between passes, a citation round-trips and shows unresolved once its work is removed, and the library never writes into the vault. |

## 11. Defaults, decision log, and open questions

### 11.1 Shipped defaults

| Setting | Default | Override / Location |
| --- | --- | --- |
| SQLite version rule | 3.51.3 and later 3.51 releases, and 3.53.0 and later; every 3.52 release refused | Hard startup assertion (D45) |
| Index & draft storage | OS local non-roaming app-data dir | `sync.json` chosen folder (D50, D66) |
| Catalog segment rollover | 500 events or 1 MiB | Internal (`4.2`, D40) |
| Catalog checkpoint threshold | 1,000 events or 16 MiB | Internal (`4.4`) |
| Transitive predicate `max_depth` | 12 | `.notes-app/predicates.json` (`6.1`) |
| Tree view `dir` & `depth` | `dir: "incoming"`, `depth: predicate.max_depth ?? 12` | Panel/view/block `dir`, `depth` (`6.3`, `W1`, D125) |
| Expression limits | 4,096 B, 128 AST nodes, depth 16, 4 nested filters, 10,000 scan rows | Hard core limits (`6`) |
| `LiveDoc` sync debounce | 150 ms idle | Tuned in Stage 4 spike (`7.2`) |
| WASM sandbox caps | 32 MiB linear memory, 5M fuel, 250 ms timeout | Host runtime config (`W4`, D123); a manifest may lower them (D128) |
| Extension payload, request, response, result size | 1 MiB each | Internal (`W4`, D128) |
| Collaboration retry backoff | 250 ms base, 2x factor, 30 s cap, ±20% jitter | Internal (`W7`, D118) |

### 11.2 Decision log

* **D1.** SQLite is a derived, per-user index kept outside the vault; block IDs are minted in the catalog and projected into SQLite so deleting or rebuilding the index never alters an ID.

* **D2.** `.notes-app/` is the single app-owned directory inside the vault; there is no `.vault/` directory.

* **D3.** Formulas and views use a bounded expression grammar. The core evaluates it in Rust over rows from typed queries, and may push a filter down to parameterized SQLite when the result is identical (D137). Raw SQL from schemas, views, or the renderer is never executed, and the renderer never sends formula text (D132).

* **D4.** Generated block IDs are internal and never written to Markdown unless the user invokes "Make portable" or inserts a block embed (`![[Note#^id]]`).

* **D5.** Comrak is the sole Markdown parser for core, indexing, and slice validation; `@lezer/markdown` is used strictly for editor presentation.

* **D6.** Live Preview hides Markdown syntax markers via `Decoration.replace` on lines without a selection while preserving line-level styling across all lines.

* **D7.** Block mirrors mount live `EditorView` instances only near/inside the viewport and render static output otherwise. The Stage 4 spike kept this over static-until-focus (2026-12-15, `docs/spikes/stage-4-editor.md`). Canvas cards (`W6`) are the exception: a card mounts an editor only while it has focus and is static output otherwise, whatever the spike decides for mirrors inside a document, because a canvas shows many cards at once.

* **D8.** All UTF-16 ↔ UTF-8 and line-ending offset conversions go through `SourceOffsetMap` at the session/core boundary.

* **D9.** Stale revisions always return a conflict and write nothing; the core never silently merges or overwrites concurrent edits.

* **D10.** Schema matching precedence is deterministic: property selectors (sorted by key, value, schema ID), then tag selectors (sorted by normalized tag, schema ID), then folder globs (most literal segments, fewest wildcards, schema ID).

* **D11.** Heading scopes own immediately following `key:: value` paragraphs; inline spans `[key:: val]` belong to their containing block without creating a child scope.

* **D12.** Duplicate keys within a single scope produce a conflict with no effective value and block inheritance from ancestor scopes rather than falling through.

* **D13.** Existing file line endings (LF, CRLF, lone CR, or mixed) are preserved per line on edit; normalizing to LF is an explicit user action.

* **D14.** Per-cell collection scans cap at 10,000 rows, returning `null` with a diagnostic on breach rather than a partial result.

* **D15.** Task status characters are declared in `.notes-app/tasks.json` (`open`, `complete`, `excluded`), falling back to `x`/`X` complete and all else open when absent.

* **D16.** Single-block mirror slice-split validation runs synchronously in the editor using the exact Comrak version compiled to WASM (compared against IPC in the Stage 4 spike).

* **D17.** App-only property values are stored as catalog events keyed by `(entity_id, key)` with per-key causal head tracking.

* **D18.** Headings carry no `^block-id` anchors in Markdown; they are addressed by heading path in Markdown and by catalog ID inside the app.

* **D19.** External moves and renames are never auto-healed silently; the app proposes single-match candidates for explicit user confirmation.

* **D20.** `backlink_count` counts distinct other notes linking to or embedding the target note, excluding self-links.

* **D21.** The expression language includes `today()` and `days_between(a, b)` for date calculations.

* **D22.** Milestone 1 stays on the existing shipped editor; inspector edits on dirty notes require saving first until Stage 4 introduces unified sessions.

* **D23.** Live Preview layout-affecting decorations (`StateField`) and IME composition rules are validated explicitly in the Stage 4 spike and W2a typography probe.

* **D24.** Native shell materials, CSS `@scope`, and WebGPU are progressive enhancements; correctness and readability never depend on them.

* **D25.** Core code never hardcodes domain note types, property names, predicates, views, or panels (except closed interop keys `tags`, `aliases` and intrinsic file fields `name`, `path`, `modified`); deleting every declared file leaves a working app.

* **D26.** Predicate `domain` and `range` lists reference schema IDs, meaning the target note must match at least one listed schema.

* **D27.** Multi-axis inheritance (`inherit_from` over predicates) is specified as deferred; until built, only the `structural` axis runs and `inherit_from` emits an info diagnostic.

* **D28.** Clearing an inherited property uses the explicit sentinel `!unset` (`"!unset"` in YAML, `unset: true` in catalog); `null` or empty values remain ordinary empty values and do not clear inheritance. Deleting an app-stored value is a different operation, `remove: true` (D147).

* **D29.** Derivation rules (`[[derive]]` in `rules/*.toml`) produce read-only virtual properties (`source: rule:<id>`); authored values always take precedence over derived values.

* **D30.** View write-backs (`on_drop`, `on_connect`) route through the exact same revision-checked patch path as the inspector.

* **D31.** Workspace layouts declare pane trees over a closed set of built-in panel kinds (`editor`, `file_tree`, `record`, `list`, `table`, `board`, `tree`, `graph`, `diagnostics`, `conflicts`, `canvas`).

* **D32.** A field declared `storage: markdown` or `storage: app` that appears in both stores at the same scope reports a storage-authority conflict instead of shadowing.

* **D33.** Cross-field constraints (`x-notes.shapes`) and state-machine guards (`x-notes.transitions`) are declared in schemas and evaluated in Rust during indexing. A transition guard may read note properties and `diagnostic_count` (D74).

* **D34.** JSON Schema `default` acts as a lowest-precedence read-only seed default during indexing and is written to Markdown only by constructors (`5.9`).

* **D35.** Executed migrations record a `migration.apply` catalog event with spec hash and outcome so they are idempotent across devices.

* **D36.** `disambiguate_by` influences link completion ranking and fix suggestions only; bare wikilink resolution remains standard across Markdown tools.

* **D37.** Constructor templates (`{{slug}}`, `{{title}}`, `{{property}}`) perform literal string substitution only and execute no code.

* **D38.** Write tokens tag app-initiated filesystem writes so the file watcher distinguishes self-writes from external edits.

* **D39.** Predicates may declare `promote` scope selectors so prose wikilinks inside matching scopes project virtual typed relation edges without altering Markdown.

* **D40.** Catalog events append to per-device NDJSON segment files (`<first-seq>.ndjson`) where no sync provider is detected or declared, and use one immutable file per event inside any provider folder until that provider passes the sync spike (D51). Decided 2026-12-15; see `docs/spikes/catalog-sync.md`.

* **D41.** Line-ending normalization to LF is never automatic and is never nudged on import or first edit.

* **D42.** Materialized cache tables (`cache_block_ancestry`, `cache_effective_properties`, `cache_relation_closure`, `cache_promoted_edges`) are maintained transactionally on the SQLite writer thread and verified against Appendix A views (`cache_block_ancestry` against `scope_ancestry`) or named code oracles (D104). `EXPLAIN QUERY PLAN` benchmarks at 50 thousand to multi-million rows verify filter pushdown before an optional closure cache is enabled.

* **D43.** The inspector renders direct scope properties first, collapses inherited/derived properties (>5) into a muted group, and hides unasserted optional fields behind "Add property".

* **D44.** `LiveDoc` sync debounces typing updates (about 150 ms) and may use conservative block-level incremental reparsing verified by differential tests against full Comrak parses.

* **D45.** The bundled SQLite must contain the WAL-reset fix. The accepted versions are 3.51.3 and later 3.51 releases, and 3.53.0 and later. Everything else is refused, including every 3.52 release (3.52.0 is the only one, and it was withdrawn) and anything below 3.51.3. Startup and CI assert the linked version.

* **D46.** Frontmatter patching uses a lossless span-preserving YAML writer validated against a corpus of comments, quoting, flow styles, anchors, and custom tags.

* **D47.** Sync-evicted / cloud-placeholder files are detected via platform attributes before reading, hydrated on demand with bounded concurrency, and never treated as deleted. Eviction is never treated as deletion until the platform confirms the path is gone, and a vault under a cloud-sync root that also carries another sync tool's marker (for example Syncthing's `.stfolder`) gets a first-run diagnostic warning.

* **D48.** *(Reserved / merged into D47)*

* **D49.** *(Reserved / merged into D47)*

* **D50.** Every app-owned SQLite database (`index.sqlite`, `drafts.sqlite`) enforces the version rule (D45) and must reside outside vaults and sync-managed folders; `drafts.sqlite` uses `synchronous = FULL`.

* **D51.** Cloud sync segment behavior (D40), eviction attributes (D47), and conflict-copy filename patterns are tracked per OS and provider in `docs/spikes/catalog-sync.md`.

* **D52.** Property scope (file root vs block) and storage placement (`markdown` vs `app`) are orthogonal; app values attach to catalog entity IDs (note or block) and follow identity transitions on rename; moving a property value to a scope of a different note is not offered and is rejected with `cross_note_move`.

* **D53.** Undeclared task status characters count as `open` with an info diagnostic when `.notes-app/tasks.json` is present.

* **D54.** Effective-property responses always include `axis` (currently `"structural"`), keeping the API stable if secondary predicate axes (D27) are ever enabled.

* **D55.** `relational_children` resolves via the schema's `x-notes.children` predicate; an unresolved predicate or missing `x-notes.children` is a compile-time diagnostic on the schema or view.

* **D56.** `on_connect` in graph/tree/board views writes a link property at the drag origin's scope using the revision-checked patch path.

* **D57.** Note aliases in frontmatter do not resolve bare `[[Alias]]` links silently; completion inserts `[[Target|Alias]]` and pairwise alias collisions are diagnosed using `disambiguate_by` keys.

* **D58.** Stage 3 benchmarks measure bounded incremental closure refresh latency vs full rebuild to determine eager vs lazy closure maintenance per predicate.

* **D59.** `x-notes.match` declares composable `property`, `tag`, `folder`, and `all` selectors compiled to typed filters (never SQL).

* **D60.** `nearest("<predicate>", "key")` traverses a predicate's closure nearest-first to return the closest asserted file-level property value, reporting a conflict diagnostic on equidistant disagreement.

* **D61.** Device-local `sync.json` stores user-declared sync roots, custom conflict-copy patterns, and any custom local app-data folder; `sync.json` and `index.sqlite` are excluded from workspace backups (`drafts.sqlite` is an opt-in snapshot).

* **D62.** "Promote" and "demote" are same-scope shortcuts of the general journaled `move_value` operation between Markdown and app storage.

* **D63.** Overwriting an existing value on a `cardinality: one` predicate via `on_connect` or CLI requires a two-step confirmation passing `replace_of` with the expected prior value; the confirmation is stateless on the core and is shared by the UI `on_connect` flow and the CLI `--replace` flag.

* **D64.** Rule compile errors report once on the rule file (`error`); per-note runtime evaluation errors yield `null` with a `warning` on that note's key.

* **D65.** Windows UNC paths and remote drives (`GetDriveType`) use the conservative placeholder/timeout read path; vaults are permitted on network drives with a warning, while SQLite files are refused there.

* **D66.** If the OS local non-roaming app-data folder is remote or unwritable, the app prompts once per session for a local folder and falls back to an in-memory read-only session if none is available.

* **D67.** `.notes-app/vault.json` stores `{ "vault_id": "<id>" }` to key per-vault device-local state independently of filesystem path.

* **D68.** Conflict-copy filename heuristics are data-driven and extensible via device-local `sync.json`.

* **D69.** Read-only vault sessions (D66, D77) run the watcher and incremental parser against an in-memory SQLite database so the view stays live without disk or vault writes.

* **D70.** Block-scope `frontmatter` and file-scope `inline` placements are non-representable; declaring either emits a non-blocking diagnostic and refuses writes.

* **D71.** `nearest()` considers asserted file-root values (authored Markdown, app catalog, derived values from rules and schema formulas, and virtual mirrors) and ignores block-scope values and unasserted seed defaults (D34).

* **D72.** *(Reserved / merged into D52)*

* **D73.** *(Reserved / merged into D33)*

* **D74.** `diagnostic_count` excludes formula/guard diagnostics (preventing self-reference) and excludes shape diagnostics when evaluated inside a `requires_if` shape condition.

* **D75.** Migrations (`5.8`) are scheduled in W5 and constructors (`5.9`) in W1, sharing Milestone 1's lossless patch and journal infrastructure.

* **D76.** Every materialized cache table has a deterministic reference oracle (`Appendix A` SQL view or named Rust oracle) verified by property-based differential tests.

* **D77.** An invalid or unwritable `vault.json` forces a read-only open with a banner offering explicit "Back up and recreate".

* **D78.** Schema fields marked `required` or `x-notes.prompt: true` with no effective value render immediately as empty tab-navigable slots in the inspector's direct tier without writing placeholder text; empty slots never take editor focus automatically when a note opens.

* **D79.** Clicking an unresolved link that belongs to a typed predicate edge passes that predicate's `range` schema IDs as hints to the constructor picker.

* **D80.** `block.extract_to_note` extracts a block/section into a new note via a constructor, preserves catalog `block_id`s across the extracted subtree through owner-change `identity.transition` events, heals anchor and heading links, and replaces the source subtree with `![[New Title]]`.

* **D81.** *(Reserved / merged into D80)*

* **D82.** Array fields in the inspector render type-aware per-item controls derived from the JSON Schema `items` subset (`type`, `enum`, `format`, `minimum`, `maximum`, `x-notes.widget`, `x-notes.kind`).

* **D83.** Stage 2 embeds the `record` panel renderer inside a minimal fixed 3-panel host (`file_tree`, `editor`, `record`), which W1 later replaces with full declared layouts.

* **D84.** `list` and `table` panels can operate as in-memory views directly over a folder, tag, schema, expression, or focus source without requiring a saved `.notes-app/views/*.json` file.

* **D85.** An authored property value (direct or inherited along the structural axis) always overrides a derivation rule (`6.2`), on every note, including the note being viewed. A view or the inspector shows the authored value and marks the derived one as overridden.

* **D86.** *(Reserved / merged into D78)*

* **D87.** *(Reserved / merged into D63)*

* **D88.** Panels support `follow_focus: true` to track the last-focused editor pane's note and cursor scope without stealing keyboard focus.

* **D89.** Built-in `diagnostics` and `conflicts` panel kinds (`W1`) render workspace diagnostics and conflicts directly without requiring saved view files (D25).

* **D90.** A `tree` view panel uses its panel's reference note as root.

* **D91.** In a `tree` view, a node reachable via multiple parents renders once at its shallowest depth with an `"also under N"` indicator.

* **D92.** *(Reserved / merged into D96)*

* **D93.** *(Reserved / merged into D99)*

* **D94.** *(Reserved / merged into D99)*

* **D95.** Transition edges with `require_input` execute atomically only when all target fields share a single store (`markdown` or `app`); cross-store transitions are disabled with a diagnostic.

* **D96.** Three read-only intrinsic file fields (`{ "file": "name" }`, `{ "file": "path" }`, `{ "file": "modified" }`) are built in and cannot collide with user property keys. In-memory `list` and `table` views take their default columns from these fields and, for `table`, from the one schema that matches every row, without hardcoding property names (`6.3`).

* **D97.** `{ "file": "modified" }` stores filesystem mtime as UTC Unix epoch milliseconds (`files.modified`), sorting nulls last without diagnostics when unavailable.

* **D98.** Session undo/redo (`Cmd+Z`) spans both Markdown buffer transactions and append-only catalog property events as unified steps, skipping stale catalog steps with a notice (`7.6`).

* **D99.** Fenced `view` code blocks embed either a saved view ID or an inline JSON view spec directly inside Markdown notes without mutating the Markdown. `"focus"` and a tree's root inside a block mean the note that contains the block, not the pane with focus. A block is interactive in Live Preview and in live transclusions, and static (at most 20 rows) in hover previews.

* **D100.** Per-panel column and sort adjustments in in-memory views persist locally in `workspace-state.json` until explicitly saved via "Save as view".

* **D101.** Two companion guides (`docs/how-the-app-works.md` and `docs/build-playbook.md`) translate this specification into plain-English explanations and ordered implementation slices.

* **D102.** `W2a` runs a cross-platform probe verifying Live Preview line-height invariance across themes and CSS `@scope` / `[data-scope-id]` fallback isolation on WebKitGTK. Editor line boxes are fixed-length base tokens a theme cannot set, so theme typography (`--text-size`, `--font-text`) applies (2026-12-15, `docs/spikes/w2a-theme-loader.md`).

* **D103.** Schema fields declare how values combine along an inheritance axis via `merge`: `override` (default), `union`, `intersect`, `min`, or `max`. A scope with a duplicate-key conflict contributes nothing, an `!unset` ends the walk, and a scope whose stored value type does not fit the mode (a list for `union` and `intersect`, a number, date, or datetime for `min` and `max`) is ignored with an `info` diagnostic that names the scope and the key. A scope with a storage-authority conflict (D32) contributes nothing, like a duplicate-key conflict. In `override`, a storage-authority conflict behaves like D12: no effective value, and inheritance stops there (`5.1`, Appendix A).

* **D104.** Caches without a pure SQL view (`cache_relation_closure`, `cache_promoted_edges`, `note_fts`) are validated in CI against named deterministic Rust reference oracles: `oracle_relation_closure` (a bounded breadth-first walk over `relation_edges` for each predicate, with the cycle check), `oracle_promoted_edges` (re-evaluates every predicate's `promote` selectors over `links` and the `effective_properties` view), and `oracle_note_fts` (rebuilds the text index from the files and compares the matches for a fixed query list) (D76).

* **D105.** *(Reserved / merged into D107)*

* **D106.** *(Reserved / merged into D107)*

* **D107.** Test and spike completion claims are scoped per platform (macOS WKWebView, Windows WebView2, Linux WebKitGTK). A result applies only to the OS and webview combinations actually tested, and simulated IME input counts as `partial`; `pass` requires native IME verification on each OS.

* **D108.** With W7 collaboration active, text undo uses client-scoped Yrs `UndoManager` while catalog property undo continues to append compensating `property.set` events (D98).

* **D109.** *(Reserved / merged into D42)*

* **D110.** The webview CSP includes `'wasm-unsafe-eval'` solely to run the core's WASM Comrak slice validator (`7.3`).

* **D111.** *(Reserved / merged into D113)*

* **D112.** *(Reserved / merged into D113)*

* **D113.** Theme styling separates token definitions (`.notes-app/themes/*.tokens.json`) from active theme bindings (`.notes-app/themes/bindings.json`). A theme binding may also be overridden per device, and visual rules (`W3`) layer custom properties above theme tokens without editing theme token files.

* **D114.** *(Reserved / merged into D116)*

* **D115.** *(Reserved / merged into D116)*

* **D116.** Recommended execution sequence: Stage 0 → Milestone 1 (Stages 1–2) → Stage 3 ∥ W2a → Stage 4 (spike gate) → W1 → W5 → W2b → W4 → W3 → W6 → W7. W1's layout reader, fallback host, docks, and command palette depend only on Stage 2 and W2a and may start before Stage 4.

* **D117.** All Appendix A views and Appendix B example configurations are normative test fixtures for differential and schema-loader tests.

* **D118.** Collaboration sync retries after transient transport errors or incomplete materialization checks use bounded exponential backoff with jitter (250 ms base, 2x factor, 30 s cap, ±20% jitter), resetting on peer ack or progress, plus a manual "Retry sync" action (`W7`).

* **D119.** A retired device that returns registers under a new device ID, loads the newest checkpoint, writes unpublished events to a local conflict report, and re-emits any unpublished `identity.mint` and `alias.add` events referenced by authored `^anchor`s in its synced Markdown files as a reconciliation batch under its new ID (`4.4`).

* **D120.** Keymap resolution (`keymap.json` over built-in defaults) evaluates `when` clauses (`&&`-joined atoms: `panel:<kind>`, `selection`, `dirty`, `clean`, `schema:<id>`, each negatable with `!`) against the active focus context; user bindings beat built-in defaults, more specific `when` clauses (more `&&`-joined atoms) beat less specific ones, and later entries in `keymap.json` win ties (`W1`).

* **D121.** A paragraph composed solely of `key:: value` lines immediately following a heading—with zero blank lines or a single blank line and no intervening block—attaches to that heading's scope; two or more blank lines detach it to the parent scope (`5.1`).

* **D122.** Schema validation and control generation support a closed JSON Schema Draft 2020-12 keyword subset (`$schema`, `$id`, `title`, `description`, `type`, `enum`, `const`, `default`, `required`, `properties`, `items`, `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `minLength`, `maxLength`, `pattern`, `format` (`date`, `date-time`, `uri`, `email`), `x-notes`); unsupported keywords are accepted without failing load, ignored, and reported once as an info diagnostic (`5.2`).

* **D123.** Each WASM extension invocation runs in a fresh Wasmtime `Store` configured with fuel and memory limits and is explicitly dropped on completion, timeout, or fuel exhaustion so linear memory, tables, and host resources never leak across invocations (`W4`).

* **D124.** Layout panel descriptors are discriminated by `kind` (`W1`): vault-global panels (`file_tree`, `diagnostics`, `conflicts`) and session-bound panels (`editor`, `record`) omit `source` and `scope`; view panels (`list`, `table`, `board`, `tree`, `graph`) carry `source` (with `tree` defaulting `source` to `{ "focus": true }` when `follow_focus: true`, D90); `id` and `name` are optional on all panel leaves and synthesize deterministic defaults at layout load time (`<layout-id>:<tree-path>:<kind>`). `canvas` panels (`W6`) carry `view` (a saved view ID) instead of `source`.

* **D125.** Across inline `tree` panels (`W1`), saved `tree` views (`6.3`), and fenced `view` blocks (D99), `predicate` is required (unless inherited from `source.view`), while `dir` (`"incoming" | "outgoing"`) defaults to `"incoming"` and `depth` defaults to the predicate's `max_depth` or `12` (`6.1`).

* **D126.** Cache tables carry a `cache_` prefix (`cache_block_ancestry`, `cache_effective_properties`, `cache_relation_closure`, `cache_promoted_edges`), so a cache never shares a name with an Appendix A oracle view; `note_fts` is its own cache and has a code oracle (D104).

* **D127.** Context slices are read-only, deterministic text packets compiled by `notes context` (and the `context.compile` request) from `.notes-app/contexts/<id>.json`, with a hard `max_chars` limit counted in characters (`W5`). The limit cuts block by block, never inside a unit, keeps the start note's header, and is an error (`context_limit_too_small`) when even that does not fit.

* **D128.** Extension manifests use a closed key set, a closed capability list, and `manifest_version` 1, and an extension module follows ABI v1: a core WASM module that exports `memory`, `alloc`, and one `(ptr, len) -> i64` function per entrypoint and imports only `notes_host.request`. An extension never runs until the user enables it on this device (`extensions-enabled.json`, outside the vault). Custom view renderers are reserved. The field tables, host requests, diagnostic codes, and fixture catalog are in `W4`.

* **D129.** A note deleted outside the app and later recreated at the same path is a new note with a new identity. The old note's app-only values stay with its orphaned identity and are offered as a review whose single candidate is the new note at that path; they move only when the person confirms (D19). A rename or move whose target is taken is refused in the planning step, before the journal is written, so nothing ever moves halfway. An orphaned identity that last lived at the target path does not make the target taken.

* **D130.** An app-only value on a block is written only once the block has a minted catalog ID, and the write mints one if the block has none (an explicit edit, `4.5`). A block without a minted ID has no app-only values, and values never attach to a fingerprint, a path, or a content hash. When a block's text disappears, its values stay with its ID and show as an orphan review (D140). They never follow identical text that appears later unless the person confirms the relink.

* **D131.** An incomplete block move (`5.7`) offers **Finish** and **Dismiss**. Finish plans again from the journal against the current revisions and applies nothing unless every revision still matches or the person confirms the changed ones. Dismiss before the commit point drops the journal and nothing else, because nothing changed. Dismiss after the commit point keeps both copies: the destination keeps the block's catalog ID (the owner-change transition is recorded), the journal is dropped, and the source copy stays as ordinary text that the next index pass gives a new generated ID. Neither action deletes text.

* **D132.** The renderer never sends formula or expression text. A saved view is requested by its ID. A view panel whose source is an inline spec or an `expression` is requested by `{ layout_id, panel_id }`. A fenced `view` block is requested by `{ note_id, rev, block_ordinal }`, where the ordinal is the block's position among the `view` blocks in the core's own parse of that revision, not a position in the editor's syntax tree. The core reads the layout file or the note, compiles the expression, and answers. A stale `rev` gets `RevisionConflict`. This governs requests the core evaluates: saving a layout file the person edited sends that file's text, expressions included.

* **D133.** A catalog property write (an app-only value set, unset, or moved) is an index change. It bumps the same generation that file changes bump, and every live query subscription whose view reads that key or entity re-evaluates and emits `query.delta` in the same tick. No view caches an app-only value across a write.

* **D134.** Expression limits fail at the smallest scope that contains them. A limit exceeded while evaluating one row's formula makes that cell `null` with a `warning` that names the limit, the row, and the formula (the D64 rule), and the other rows render. A limit exceeded by the view's own source or filter scan fails the view with an `error` that names the limit and the count. No partial result is shown, because it would depend on scan order.

* **D135.** The atom `schema:<id>` in a `when` clause is true when the focused note matches that schema, among all the schemas it matches. D10 orders matching schemas for property resolution and does not pick one for `when`, so a note that matches two schemas satisfies both `schema:` atoms. The match set is recomputed when the note's properties change.

* **D136.** `in_degree` counts stored incoming relation edges only, as the `note_link_metrics` view in Appendix A defines it. The virtual rows that `inverse` and `symmetric` predicates add are for traversal and display and are not counted, so a symmetric edge is never counted once per direction.

* **D137.** When the spec and the code disagree, a format written into the vault or read by other tools follows the spec and the code changes, and anything internal follows the code and the spec is amended. The known cases: (1) catalog property events follow `4.2` as written, and since the app has never shipped there are no old events to read; (2) line endings are read left to right, a CR directly before an LF is one CRLF terminator, any other CR is a lone CR terminator, and an LF then a CR is two terminators (`5.4`); (3) invalid UTF-8 may be shown with replacement characters only in a read-only editor, and that text never reaches a patch, a save, an offset map, or the catalog (`5.4`); (4) formulas are evaluated in Rust over rows from typed queries, and SQL pushdown is an optional optimization whose results must equal the Rust evaluator's on randomized tests (D3); (5) rule output variables are `--rule-<token>`, never `--note-*` (`W3`); (6) `predicate` is a top-level key of a `tree` panel, saved view, or view block (D125); (7) a saved view's `rules` key is validated as a list of strings, stored, and written back unchanged, and `W3` applies it.

* **D138.** A checkpoint lists the retirements it applied: each retired device ID and the last sequence seen from it. A device reads every retirement record in the vault and applies its cut-off before it compacts a checkpoint. A loader that knows a retirement a checkpoint does not list rejects that checkpoint with a diagnostic and uses the newest one that lists it, or replays from event files when none does (except as D152 allows). Event files are pruned only under a checkpoint that lists every retirement the vault records. The app has never shipped, so no earlier checkpoint needs repair.

* **D139.** When the loader merges incomparable checkpoints, block locations are not taken from either snapshot. They are recomputed by replaying every `identity.transition` in causal order (vector clock, ties by device ID and then sequence). Covered event files are kept until a checkpoint that dominates both exists.

* **D140.** Block orphan reviews and note relink reviews are derived. The core recomputes them from the catalog and the files at every open and after each reconciliation, so a restart loses none. A dismissal is stored in `dismissed-reviews.json` in the per-vault app data, keyed by the identity and its candidate set, and the review returns only when its candidates change. Reviews appear in the built-in `diagnostics` panel (D89); each row has Confirm and Dismiss, and a note relink row works like a block one. No new panel kind is added.

* **D141.** Finishing an interrupted rename or move journal when a vault opens runs the same completion code as a rename that finishes in a session: the same `identity.transition` events and the same `FileRenamed` report.

* **D142.** Adding a property to a block whose last line ends in a block anchor (`^id`) inserts the new text before the anchor, so the anchor stays the last token of the block.

* **D143.** An empty link slot opens a picker with the same suggestion ranking and labels as `[[` completion (D57), limited to the field's predicate `range` when one is declared. Choosing a note writes the link through the revision-checked patch path. A default shown muted has a "Set value" action that writes it as an authored value in the field's declared storage (D78, D82); a field with no default has no such action.

* **D144.** `on_connect` (D56) checks the predicate's declared `domain` (the source note) and `range` (the target note) before it writes. If either check fails, the person sees which side fails and confirms before the write. Confirming writes the link, and the usual non-blocking diagnostic then appears. A predicate with no declared `domain` or `range` is not checked.

* **D145.** `nearest()` never skips an unreadable note silently. Each evaluation that skipped notes adds one `info` diagnostic that gives the count and the first five paths, so a result that came from a shorter walk can be traced.

* **D146.** Live Preview decorations are rebuilt only for the ranges a transaction changed (mapped through it) and for the visible viewport plus a margin. A full rebuild happens on a theme change and on file load. No target number is set; the Stage 4 spike records the cost before and after. A fenced `view` block is identified by the core's ordinal (D132), never by a position in the Lezer tree.

* **D147.** The catalog has two ways to clear an app-stored value, and they differ. `{ "key", "unset": true, "heads" }` writes the `!unset` sentinel: the scope holds "no value here" and the inheritance walk stops (D28). `{ "key", "remove": true, "heads" }` deletes the stored value: the scope has no app entry and inheritance resumes. Setting `null` is an ordinary empty value. Undo of a first write appends `remove`, never `unset`, because undoing must not start blocking an inherited value. `catalog.set_property` accepts `value`, `unset`, or `remove`, each revision-checked against the current heads.

* **D148.** `notes patch` and every other CLI write refuse a note that has an unsaved draft in `drafts.sqlite` for this vault on this device, with code `note_has_unsaved_draft` and exit code `1`. The check opens the draft store read-only and never writes it. The CLI creates no lock files. A draft left by a crash also blocks the patch until the person restores or discards it in the app. An edit that is dirty but has no draft yet is covered by the revision check: when the session next sees the changed file, it shows the conflict of `7.6` and nothing is overwritten. A draft on another device is not visible, and the same revision check covers it.

* **D149.** A save never waits for indexing. It completes on the revision-checked file write and the catalog identity step, and the index catches up through the bounded queue. While a large vault is still being indexed, a save takes the same time as on an idle one, and search and view results lag until `index_updated`.

* **D150.** `disambiguate_by` is declared on link-type fields (`6.4`) and works in two places. Ranking: when `[[` is completed inside a link-type field's value, candidates whose values for that field's keys match the current note's values rank first; completion in prose has no field and no such ranking. Labels and collisions (D57): a schema's keys are the `disambiguate_by` keys of its link-type fields, in field declaration order with repeats dropped, and a candidate's label is its name followed by `key: value` for its own schema's keys that have a value, in that order.

* **D151.** Writers are kept apart by two short-held OS advisory locks, never by lock files and never by the index writer lock. The note lock: while a write replaces a note's file, the writer locks the note file itself, confirms the path still names the file it locked, re-reads it, compares the revision, writes the temporary file, renames it over the note, and releases. The counter lock: allocating a device sequence number, bumping a counter, and appending a catalog event hold a lock on `device.json` (D67) for that step only. The OS releases both when a process exits, so neither can go stale. Indexing holds only the index writer lock, which saves and CLI writes never take, so a save never waits for indexing (D149). Where the OS or folder does not support the note lock, as on some network and cloud-provider folders, the revision check alone applies and the residual race stays a documented limit.

* **D152.** A checkpoint that does not list a retirement, but covers no unlisted retired device beyond its cut-off, holds nothing that retirement excludes. The loader still rejects it (D138), except when it covers events that the accepted checkpoints and the event files on disk do not supply; then it is loaded. This keeps values visible after two devices each retire another before seeing each other's retirement: whatever was pruned was acknowledged by every device then registered, so the retiring device had seen it. A checkpoint loaded this way never authorizes pruning.

* **D153.** A schema field that declares `formula` yields a derived value (source `formula`) in the same tier as a derivation rule (D29), and one precedence order holds wherever the key is read: the inspector, views, queries, and `nearest()` on a linked note. An authored or app value beats the formula, including a value inherited along the structural axis (D85). The formula beats a seed default (D34). The formula is not evaluated for a note that has such a value; the inspector marks it overridden and the response carries an info diagnostic naming the field. A formula that returns `null` yields no derived value. A rule and a formula that give the same key different non-null values conflict as two rules do (D29).

* **D154.** A theme opts in to a native window material with one token, `--window-material`, in its `tokens` map. Allowed values: `none` (the default when the token is absent), `auto` (the platform's default: vibrancy on macOS, Mica on Windows, `none` on Linux), `vibrancy` (macOS), `mica` (Windows), and `acrylic` (Windows). The shell reads the token from the active theme, including a device-local binding override (D113), and it has no CSS effect. On a device the value resolves to `none` when the OS does not offer the named material, when OS reduced transparency is on, or when the value is not in this list; an unknown value also reports an info diagnostic on the theme file. Visual rules (`W3`) and extensions cannot set it. The chrome surface tokens (such as `--surface-sidebar`) stay the opaque fallback.

* **D155.** A visual rule can set one more token, `style_tag`, so the free-form CSS file (and nothing else) can give an individual item its own design. The value is a name matching `^[a-z][a-z0-9-]{0,31}$`, or an array of such names. A tag needs no declaration: a rule creates it by using it. Unlike the other tokens, tags accumulate: every matching rule adds its tags, duplicates are dropped, and the order is the order the rules matched. An item carries at most 8 tags, and extras are ignored with a `warning` on the rule file. The renderer emits the result as `data-style="<tag> <tag>"` on the item's root element (note, row, card, node, file tree item, or block) and emits no attribute when there are none, so CSS selects it with `[data-style~="name"]`. A value that does not match the pattern is dropped with a `warning` on the rule file (file and line), and the rest of the rule still applies. A tag never carries CSS.
* **D156.** `docs/free-form-css.md` is a binding companion specification. The free-form CSS file and the style maker are step `W2c`; the layout maker is step `W1b`. There is one user stylesheet, `.notes-app/themes/free-form.css`, off on each device until that device turns it on, loaded in the `user-override` layer below a short list of protected rules. It ships with no content and the app declares nothing through it (invariant 10). The page policy keeps allowing remote images, because notes display them; the core keeps the stylesheet off the network by dropping every non-local address, and the policy limits fonts to `'self'` and `data:`. If the companion and this roadmap disagree, the roadmap wins.

* **D157.** `docs/encyclopedia-library.md` is a binding companion specification for workstream `W8`, the Encyclopedia Library, and its decisions E1 to E10 are accepted. The library and its indexes live in per-user app data, never in a vault or a sync-managed folder, and follow the SQLite version rule (D45, D50). Source works are read only. A citation is a standard Markdown link with the `ref:` scheme and a readable label, written only on an explicit action; it is an external link to the vault index, so it never counts toward `backlink_count` or `in_degree`. If the companion and this roadmap disagree, the roadmap wins.

### 11.3 Open questions

1. **YAML writer corpus selection (D46).** Benchmark `yaml-edit`, `noyalib`, `oneyaml`, and `yamlpath`/`yamlpatch` against the preservation corpus in Stage 2 before locking the crate dependency.

## Appendix A — Reference `schema.sql`

Derived per-user SQLite index schema (`index.sqlite`). Every table and view here is rebuildable from `<vault>/*.md` and `<vault>/.notes-app/`. Views define the normative semantics used as oracles (D42, D76, D117) for materialized cache tables. Cache tables use a `cache_` prefix (D126), so none of them shares a name with a view here.

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;

-- ---------------------------------------------------------------------------
-- 1. Files and Blocks
-- ---------------------------------------------------------------------------

CREATE TABLE files (
  file_id        TEXT PRIMARY KEY,          -- catalog entity ID for the note
  path           TEXT NOT NULL UNIQUE,      -- vault-relative NFC path
  title          TEXT NOT NULL,             -- basename without .md
  content_hash   TEXT NOT NULL,             -- BLAKE3 hex
  revision       INTEGER NOT NULL,          -- monotonic index revision
  modified       INTEGER,                   -- UTC Unix epoch ms (D97), NULL if stat unavailable
  line_ending    TEXT NOT NULL              -- 'lf' | 'crlf' | 'cr' | 'mixed'
);

CREATE TABLE blocks (
  block_id       TEXT PRIMARY KEY,          -- canonical catalog ID (D1)
  file_id        TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  parent_id      TEXT REFERENCES blocks(block_id) ON DELETE CASCADE, -- NULL => file root
  kind           TEXT NOT NULL,             -- 'heading' | 'paragraph' | 'list_item' | 'task' | 'quote' | 'callout' | 'table' | 'code'
  heading_level  INTEGER,                   -- 1..6 when kind = 'heading', else NULL
  heading_path   TEXT NOT NULL,             -- normalized heading path
  authored_anchor TEXT,                     -- e.g. 'ab12cd34' without '^', or NULL
  task_status    TEXT,                      -- single char when kind = 'task', else NULL
  task_counts    TEXT,                      -- 'open' | 'complete' | 'excluded' | NULL (D15)
  byte_start     INTEGER NOT NULL,
  byte_end       INTEGER NOT NULL,
  ordinal        INTEGER NOT NULL
);

CREATE INDEX idx_blocks_file ON blocks(file_id, ordinal);
CREATE INDEX idx_blocks_parent ON blocks(parent_id);
CREATE UNIQUE INDEX idx_blocks_anchor ON blocks(file_id, authored_anchor) WHERE authored_anchor IS NOT NULL;

CREATE TABLE block_aliases (
  alias_id       TEXT PRIMARY KEY,
  canonical_id   TEXT NOT NULL
);

CREATE VIEW block_resolution AS
SELECT
  ba.alias_id AS query_id,
  b.block_id  AS canonical_id,
  b.file_id,
  f.path      AS file_path,
  b.byte_start,
  b.byte_end
FROM block_aliases ba
JOIN blocks b ON b.block_id = ba.canonical_id
JOIN files f  ON f.file_id  = b.file_id
UNION ALL
SELECT
  b.block_id  AS query_id,
  b.block_id  AS canonical_id,
  b.file_id,
  f.path      AS file_path,
  b.byte_start,
  b.byte_end
FROM blocks b
JOIN files f ON f.file_id = b.file_id;

-- ---------------------------------------------------------------------------
-- 2. Properties & Effective Property Oracles (D12, D28, D32, D52, D71, D103)
-- ---------------------------------------------------------------------------

CREATE TABLE properties (
  prop_id        INTEGER PRIMARY KEY AUTOINCREMENT,
  file_id        TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  scope_id       TEXT NOT NULL,             -- file_id (file root) or block_id
  key            TEXT NOT NULL,             -- normalized NFC key
  value_text     TEXT,                      -- normalized scalar/JSON representation; NULL when value_type = 'unset'
  value_num      REAL,                      -- populated for number, date and datetime values (date and datetime as epoch ms)
  value_type     TEXT NOT NULL,             -- 'text' | 'number' | 'boolean' | 'date' | 'datetime' | 'link' | 'enum' | 'list' | 'unset'
  origin         TEXT NOT NULL,             -- 'frontmatter' | 'line' | 'span' | 'catalog'
  byte_start     INTEGER,                   -- NULL for origin = 'catalog'
  byte_end       INTEGER,                   -- NULL for origin = 'catalog'
  catalog_heads  TEXT                       -- JSON array of head event IDs when origin = 'catalog'
);

CREATE INDEX idx_properties_scope_key ON properties(file_id, scope_id, key);
CREATE INDEX idx_properties_key_val ON properties(key, value_text);

-- Per-note field rules, resolved from the matched schemas by Rust (first match wins, 5.2).
-- A key with no row here is an ordinary `override` field.
CREATE TABLE field_rules (
  file_id        TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  key            TEXT NOT NULL,
  merge_mode     TEXT NOT NULL DEFAULT 'override'
                 CHECK (merge_mode IN ('override', 'union', 'intersect', 'min', 'max')),  -- D103
  PRIMARY KEY (file_id, key)
) WITHOUT ROWID;

-- Scope ancestry oracle (depth 0 = self, depth 1 = parent, ..., root = file_id)
CREATE VIEW scope_ancestry AS
WITH RECURSIVE chain(file_id, start_scope_id, ancestor_scope_id, depth) AS (
  SELECT file_id, file_id, file_id, 0 FROM files
  UNION ALL
  SELECT file_id, block_id, block_id, 0 FROM blocks
  UNION ALL
  SELECT
    c.file_id,
    c.start_scope_id,
    COALESCE(b.parent_id, b.file_id),
    c.depth + 1
  FROM chain c
  JOIN blocks b ON b.block_id = c.ancestor_scope_id
  WHERE c.ancestor_scope_id <> c.file_id
)
SELECT file_id, start_scope_id, ancestor_scope_id, depth FROM chain;

-- Per-scope status detecting duplicate keys (D12) and cross-store collisions (D32)
CREATE VIEW scope_key_status AS
SELECT
  file_id,
  scope_id,
  key,
  COUNT(*) AS entry_count,
  SUM(CASE WHEN origin = 'catalog' THEN 1 ELSE 0 END) AS catalog_count,
  SUM(CASE WHEN origin <> 'catalog' THEN 1 ELSE 0 END) AS markdown_count,
  CASE
    WHEN COUNT(*) > 1 AND SUM(CASE WHEN origin = 'catalog' THEN 1 ELSE 0 END) > 0
         AND SUM(CASE WHEN origin <> 'catalog' THEN 1 ELSE 0 END) > 0 THEN 'storage_conflict'
    WHEN COUNT(*) > 1 THEN 'duplicate_conflict'
    WHEN MAX(value_type) = 'unset' THEN 'unset'
    ELSE 'valid'
  END AS status
FROM properties
GROUP BY file_id, scope_id, key;

-- Structural-axis oracle for `override` fields (D12, D28, D32): walks from start_scope_id up to file_id and stops
-- at the shallowest scope holding a conflict (blocking fallthrough), an 'unset' barrier (D28), or a valid value.
-- Keys whose field rule names a combining mode are read from the views further down instead.
CREATE VIEW effective_properties_override AS
WITH ranked AS (
  SELECT
    sa.file_id,
    sa.start_scope_id AS scope_id,
    sks.key,
    sa.ancestor_scope_id AS source_scope_id,
    sa.depth,
    sks.status,
    ROW_NUMBER() OVER (
      PARTITION BY sa.file_id, sa.start_scope_id, sks.key
      ORDER BY sa.depth ASC
    ) AS rn
  FROM scope_ancestry sa
  JOIN scope_key_status sks
    ON sks.file_id = sa.file_id AND sks.scope_id = sa.ancestor_scope_id
  LEFT JOIN field_rules fr
    ON fr.file_id = sa.file_id AND fr.key = sks.key
  WHERE COALESCE(fr.merge_mode, 'override') = 'override'
)
SELECT
  r.file_id,
  r.scope_id,
  r.key,
  CASE WHEN r.status = 'valid' THEN p.value_text ELSE NULL END AS value_text,
  CASE WHEN r.status = 'valid' THEN p.value_num  ELSE NULL END AS value_num,
  CASE WHEN r.status = 'valid' THEN p.value_type ELSE NULL END AS value_type,
  CASE WHEN r.status = 'valid' THEN p.origin     ELSE NULL END AS origin,
  r.source_scope_id,
  r.depth,
  'structural' AS axis,
  r.status
FROM ranked r
LEFT JOIN properties p
  ON r.status = 'valid'
 AND p.file_id = r.file_id
 AND p.scope_id = r.source_scope_id
 AND p.key = r.key
WHERE r.rn = 1
  AND r.status <> 'unset';

-- The four combining modes (5.1, D103). For each start scope and key, the scopes that contribute are the ones that
-- hold exactly one value ('valid'). A scope with a duplicate-key or two-store conflict contributes nothing and the
-- walk goes on past it. An 'unset' scope ends the walk: it and every scope above it contribute nothing (D28).
CREATE VIEW merge_contributors AS
WITH walk AS (
  SELECT
    sa.file_id,
    sa.start_scope_id AS scope_id,
    sks.key,
    sa.ancestor_scope_id AS source_scope_id,
    sa.depth,
    sks.status,
    fr.merge_mode,
    MIN(CASE WHEN sks.status = 'unset' THEN sa.depth END)
      OVER (PARTITION BY sa.file_id, sa.start_scope_id, sks.key) AS unset_depth
  FROM scope_ancestry sa
  JOIN scope_key_status sks
    ON sks.file_id = sa.file_id AND sks.scope_id = sa.ancestor_scope_id
  JOIN field_rules fr
    ON fr.file_id = sa.file_id AND fr.key = sks.key AND fr.merge_mode <> 'override'
)
SELECT
  w.file_id, w.scope_id, w.key, w.merge_mode, w.source_scope_id, w.depth,
  p.prop_id, p.value_text, p.value_num, p.value_type, p.origin
FROM walk w
JOIN properties p
  ON p.file_id = w.file_id AND p.scope_id = w.source_scope_id AND p.key = w.key
WHERE w.status = 'valid'
  AND (w.unset_depth IS NULL OR w.depth < w.unset_depth);

-- union: every item found in any contributing list. intersect: the items found in every contributing list, so a
-- contributing empty list empties the result. Only scopes holding a list contribute. Lists compare as sets, and
-- `depth` is that of the nearest contributing scope because a combined value has no single source.
CREATE VIEW effective_list_properties AS
WITH c AS (
  SELECT * FROM merge_contributors
  WHERE merge_mode IN ('union', 'intersect') AND value_type = 'list'
), n AS (
  SELECT file_id, scope_id, key, merge_mode, COUNT(*) AS scopes, MIN(depth) AS depth
  FROM c
  GROUP BY file_id, scope_id, key, merge_mode
), counted AS (
  SELECT c.file_id, c.scope_id, c.key, je.value AS item, COUNT(DISTINCT c.prop_id) AS in_scopes
  FROM c, json_each(c.value_text) AS je
  GROUP BY c.file_id, c.scope_id, c.key, je.value
)
SELECT
  n.file_id, n.scope_id, n.key, n.merge_mode,
  COALESCE((
    SELECT json_group_array(k.item) FROM counted k
    WHERE k.file_id = n.file_id AND k.scope_id = n.scope_id AND k.key = n.key
      AND (n.merge_mode = 'union' OR k.in_scopes = n.scopes)
  ), '[]') AS value_text,
  n.depth
FROM n;

-- min / max: the smallest or largest value among the contributing scopes that hold a number, date, or datetime,
-- compared by value_num. `depth` is that of the nearest contributing scope.
CREATE VIEW effective_extreme_properties AS
SELECT file_id, scope_id, key, merge_mode, value_text, value_num, value_type, depth
FROM (
  SELECT
    c.file_id, c.scope_id, c.key, c.merge_mode, c.value_text, c.value_num, c.value_type,
    MIN(c.depth) OVER (PARTITION BY c.file_id, c.scope_id, c.key) AS depth,
    ROW_NUMBER() OVER (
      PARTITION BY c.file_id, c.scope_id, c.key
      ORDER BY CASE c.merge_mode WHEN 'min' THEN c.value_num END ASC,
               CASE c.merge_mode WHEN 'max' THEN c.value_num END DESC,
               c.depth, c.prop_id
    ) AS rn
  FROM merge_contributors c
  WHERE c.merge_mode IN ('min', 'max')
    AND c.value_type IN ('number', 'date', 'datetime')
    AND c.value_num IS NOT NULL
)
WHERE rn = 1;

-- The effective value of every key in every scope, whatever its merge mode. This is the oracle that the
-- effective_properties cache is compared with (D42, D104).
CREATE VIEW effective_properties AS
SELECT file_id, scope_id, key, value_text, value_num, value_type, origin, source_scope_id, depth, axis, status
FROM effective_properties_override
UNION ALL
SELECT file_id, scope_id, key, value_text, NULL, 'list', NULL, NULL, depth, 'structural', 'valid'
FROM effective_list_properties
UNION ALL
SELECT file_id, scope_id, key, value_text, value_num, value_type, NULL, NULL, depth, 'structural', 'valid'
FROM effective_extreme_properties;

-- File-root effective properties oracle used by nearest() (D60, D71)
CREATE VIEW file_effective_properties AS
SELECT
  file_id,
  key,
  value_text,
  value_num,
  value_type,
  origin,
  status
FROM effective_properties
WHERE scope_id = file_id
  AND status = 'valid';

-- ---------------------------------------------------------------------------
-- 3. Links, Relations, and Metrics (D20, D39, 6.1)
-- ---------------------------------------------------------------------------

CREATE TABLE links (
  link_id        INTEGER PRIMARY KEY AUTOINCREMENT,
  source_file_id TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  source_block_id TEXT REFERENCES blocks(block_id) ON DELETE CASCADE,
  target_raw     TEXT NOT NULL,
  target_file_id TEXT REFERENCES files(file_id) ON DELETE SET NULL,
  target_anchor  TEXT,
  is_embed       INTEGER NOT NULL DEFAULT 0,
  byte_start     INTEGER NOT NULL,
  byte_end       INTEGER NOT NULL
);

CREATE INDEX idx_links_target ON links(target_file_id);
CREATE INDEX idx_links_source ON links(source_file_id);

-- Typed relation edges: authored link properties + promoted prose links (D39)
CREATE TABLE relation_edges (
  edge_id        INTEGER PRIMARY KEY AUTOINCREMENT,
  predicate      TEXT NOT NULL,
  source_file_id TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  source_scope_id TEXT NOT NULL,
  target_raw     TEXT NOT NULL,
  target_file_id TEXT REFERENCES files(file_id) ON DELETE SET NULL,
  origin         TEXT NOT NULL,             -- 'authored' | 'promoted' | 'both'
  byte_start     INTEGER,
  byte_end       INTEGER
);

CREATE INDEX idx_rel_edges_pred_src ON relation_edges(predicate, source_file_id);
CREATE INDEX idx_rel_edges_pred_tgt ON relation_edges(predicate, target_file_id);

-- Note-level link & relation metrics oracle (D20, 6.1)
CREATE VIEW note_link_metrics AS
SELECT
  f.file_id,
  (
    SELECT COUNT(DISTINCT l.source_file_id)
    FROM links l
    WHERE l.target_file_id = f.file_id
      AND l.source_file_id <> f.file_id
  ) AS backlink_count,
  (
    SELECT COUNT(*)
    FROM relation_edges re
    WHERE re.target_file_id = f.file_id
      AND re.origin IN ('authored', 'promoted', 'both')
  ) AS in_degree
FROM files f;

-- ---------------------------------------------------------------------------
-- 4. Schema Matches, Diagnostics, and FTS5
-- ---------------------------------------------------------------------------

CREATE TABLE schema_matches (
  file_id        TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  schema_id      TEXT NOT NULL,
  priority       INTEGER NOT NULL,
  PRIMARY KEY (file_id, schema_id)
);

CREATE TABLE diagnostics (
  diag_id        INTEGER PRIMARY KEY AUTOINCREMENT,
  file_id        TEXT REFERENCES files(file_id) ON DELETE CASCADE,
  scope_id       TEXT,
  severity       TEXT NOT NULL,             -- 'error' | 'warning' | 'info'
  code           TEXT NOT NULL,
  message        TEXT NOT NULL,
  source_tag     TEXT NOT NULL,             -- 'parse' | 'schema' | 'shape' | 'storage' | 'formula' | 'guard' | 'rule:<id>' | 'sync'
  byte_start     INTEGER,
  byte_end       INTEGER
);

CREATE VIRTUAL TABLE note_fts USING fts5(
  file_id UNINDEXED,
  title,
  body,
  tags
);
```

## Appendix B — Example files

These files are normative test fixtures (D117) illustrating the schemas, predicates, views, layouts, keymaps, rules, migrations, and themes described in this specification.

### `.notes-app/schemas/item.schema.json`

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "item",
  "title": "Item",
  "type": "object",
  "required": ["type", "status"],
  "properties": {
    "type": {
      "type": "string",
      "const": "item",
      "x-notes": { "storage": "markdown", "placement": "frontmatter" }
    },
    "status": {
      "type": "string",
      "enum": ["backlog", "active", "blocked", "done"],
      "default": "backlog",
      "x-notes": { "storage": "markdown", "placement": "frontmatter", "merge": "override" }
    },
    "priority": {
      "type": "integer",
      "minimum": 1,
      "maximum": 5,
      "x-notes": { "storage": "markdown", "placement": "frontmatter", "widget": "rating", "prompt": true }
    },
    "parent": {
      "type": "string",
      "x-notes": {
        "kind": "link",
        "storage": "markdown",
        "placement": "frontmatter",
        "mirror": "subitems",
        "disambiguate_by": ["status"]
      }
    },
    "score": {
      "type": "number",
      "x-notes": { "storage": "app" }
    },
    "tags": {
      "type": "array",
      "items": { "type": "string" },
      "x-notes": { "storage": "markdown", "placement": "frontmatter", "merge": "union" }
    }
  },
  "x-notes": {
    "match": [
      { "property": "type", "equals": "item" }
    ],
    "children": "parent",
    "shapes": [
      {
        "requires_if": {
          "when": "property(\"status\") == \"blocked\"",
          "fields": ["parent"]
        }
      }
    ],
    "transitions": {
      "field": "status",
      "edges": [
        { "from": "backlog", "to": "active" },
        { "from": "active", "to": "blocked", "require_input": ["parent"] },
        { "from": "active", "to": "done", "guard": "task_count == 0 || task_progress == 1" }
      ]
    },
    "constructor": {
      "path": "Entries/{{slug}}.md",
      "properties": {
        "type": "item",
        "status": "backlog"
      },
      "body": "# {{title}}\n\n## Notes\n"
    }
  }
}
```

### `.notes-app/predicates.json`

```json
{
  "parent": {
    "inverse": "subitems",
    "acyclic": true,
    "cardinality": "one",
    "domain": ["item"],
    "range": ["item"]
  },
  "depends_on": {
    "inverse": "blocks",
    "transitive": true,
    "max_depth": 12,
    "acyclic": true,
    "domain": ["item"],
    "range": ["item"],
    "promote": [
      { "where": "property(\"role\") == \"dependencies\"" }
    ]
  }
}
```

### `.notes-app/tasks.json`

```json
[
  { "char": " ", "label": "Open", "counts": "open" },
  { "char": "/", "label": "In Progress", "counts": "open" },
  { "char": "x", "label": "Done", "counts": "complete" },
  { "char": "X", "label": "Done", "counts": "complete" },
  { "char": "-", "label": "Cancelled", "counts": "excluded" }
]
```

### `.notes-app/views/active-items.json`

```json
{
  "id": "active-items",
  "name": "Active Items",
  "kind": "board",
  "source": { "schema": "item" },
  "group_by": "status",
  "fields": [
    { "file": "name" },
    "priority",
    "parent",
    { "file": "modified" }
  ],
  "sort": [
    { "field": "priority", "dir": "asc" },
    { "field": { "file": "name" }, "dir": "asc" }
  ],
  "on_drop": { "set": "status" },
  "on_connect": { "predicate": "depends_on" },
  "rules": ["high-priority-accent"]
}
```

### `.notes-app/layouts/workbench.json`

```json
{
  "id": "workbench",
  "name": "Default Workbench",
  "root": {
    "type": "row",
    "weights": [0.65, 0.35],
    "children": [
      {
        "tabs": [
          { "kind": "editor" }
        ]
      },
      {
        "type": "column",
        "weights": [0.6, 0.4],
        "children": [
          {
            "tabs": [
              { "kind": "record", "follow_focus": true },
              { "kind": "tree", "follow_focus": true, "predicate": "parent" }
            ]
          },
          {
            "tabs": [
              { "kind": "diagnostics" },
              { "kind": "conflicts" }
            ]
          }
        ]
      }
    ]
  },
  "docks": {
    "left": {
      "tabs": [
        { "kind": "file_tree" },
        { "kind": "list", "source": { "schema": "item" } }
      ]
    }
  }
}
```

### `.notes-app/keymap.json`

```json
[
  { "key": "Mod-p", "command": "palette.open" },
  { "key": "Mod-Shift-e", "command": "block.extract_to_note", "when": "panel:editor" },
  { "key": "Mod-Shift-m", "command": "block.make_portable", "when": "panel:editor" },
  { "key": "Mod-Shift-f", "command": "inspector.fill_properties", "when": "panel:record" }
]
```

### `.notes-app/rules/item-rules.toml`

```toml
[[derive]]
id = "needs-attention"
when = "property(\"status\") == \"active\" && property(\"priority\") <= 2"
set = { needs_attention = true }

[[style]]
id = "high-priority-accent"
target = "card"
when = "property(\"priority\") == 1"
set = { accent = "var(--color-danger)", badge_text = "P1" }
```

### `.notes-app/migrations/rename-tied-to.json`

```json
{
  "id": "rename-tied-to",
  "description": "Rename tied_to predicate to depends_on and move score to app storage",
  "steps": [
    { "rename_predicate": { "from": "tied_to", "to": "depends_on" } },
    { "change_storage": { "field": "score", "from": "markdown", "to": "app" } }
  ]
}
```

### `.notes-app/contexts/neighborhood.json`

```json
{
  "id": "neighborhood",
  "name": "Neighborhood",
  "hops": [
    { "predicate": "parent", "dir": "outgoing", "depth": 2 },
    { "predicate": "depends_on", "dir": "outgoing", "depth": 1 }
  ],
  "include": {
    "fields": ["status", { "file": "path" }],
    "blocks": ["heading", "task"]
  },
  "max_chars": 6000,
  "format": "markdown"
}
```

### `.notes-app/extensions/example-ext/manifest.json`

```json
{
  "manifest_version": 1,
  "id": "example-ext",
  "name": "Example extension",
  "version": "1.0.0",
  "module": "module.wasm",
  "capabilities": ["read_notes", "propose_patches", "register_command", "register_exporter"],
  "entrypoints": [
    { "name": "run_alpha", "kind": "command", "title": "Run Alpha", "category": "Extensions", "when": "panel:editor && !dirty" },
    { "name": "export_bravo", "kind": "exporter", "title": "Export Bravo", "produces": "txt" }
  ],
  "limits": { "memory_mib": 16, "fuel": 2000000, "timeout_ms": 100 }
}
```

The command registers as `ext.example-ext.run_alpha`. This file is the `all-kinds` fixture's starting point (D117, D128).

### `.notes-app/themes/bindings.json` and `paper.tokens.json`

```json
{
  "default": "paper"
}
```

```json
{
  "id": "paper",
  "name": "Warm Paper",
  "tokens": {
    "--surface-canvas": "#faf8f5",
    "--surface-sidebar": "#f2efe9",
    "--ink-primary": "#1f1d1a",
    "--ink-muted": "#6e6960",
    "--color-accent": "#2b5b84",
    "--color-danger": "#b83a2d"
  }
}
```

A theme opts in to a native window material with one more entry, `"--window-material": "auto"` (D154). Without it the value is `none`.

## Appendix C — Traceability

| Topic | Primary section(s) | Key decisions |
| --- | --- | --- |
| SQLite version rule, WAL settings, index & draft placement | §3, §9, Appendix A | D1, D45, D50, D65, D66, D69 |
| Vault identity, catalog segments, checkpoints, retirement | §4.1–§4.4 | D2, D17, D40, D51, D67, D77, D119 |
| Block identity, fingerprinting, aliasing, `^block-id` anchors | §4.5, §5.6, §5.7 | D1, D4, D18, D19 |
| Import, export, backup, sync eviction, conflict copies | §4.6, §4.7 | D38, D47, D51, D61, D68 |
| Scopes, inheritance, `!unset`, storage authority, move value | §5.1, Appendix A | D11, D12, D27, D28, D32, D52, D54, D62, D70, D103, D121 |
| Typed schemas, match selectors, shapes, transitions, defaults | §5.2, Appendix B | D10, D25, D26, D33, D34, D59, D95, D122 |
| Task statuses | §5.1, Appendix B | D15, D53 |
| Inspector controls, tiers, empty slots, Stage 2 host | §5.3 | D43, D78, D82, D83 |
| `SourceOffsetMap`, line endings, lossless YAML/Markdown patching | §5.4, §5.5 | D8, D9, D13, D41, D46 |
| Migrations and constructors (`extract_to_note`) | §5.8, §5.9, W1, W5 | D35, D37, D75, D79, D80 |
| Expression grammar, `nearest()`, caches, predicates, link promotion | §6, §6.1, Appendix A | D3, D14, D20, D21, D39, D42, D55, D58, D60, D71, D74, D76, D104, D126 |
| Derivation rules, saved views, `on_connect`, view blocks, disambiguation | §6.2–§6.4 | D29, D30, D36, D56, D57, D63, D64, D84, D85, D96, D97, D99, D100, D153 |
| Stage 4 spike, sessions, live mirrors, Live Preview, cross-store undo | §7.1–§7.6 | D5, D6, D7, D16, D22, D23, D44, D98, D107, D110 |
| Workbench layouts, themes, rules, WASM sandbox, CLI, canvas, collab | §8 (W1–W7), §9, Appendix B | D24, D31, D88–D91, D102, D108, D113, D116, D118, D120, D123, D124, D125, D127, D128, D154, D155, D156 |
| Companion guides, normative fixtures | §0, Appendix A, Appendix B | D101, D117 |
| Review fixes: identity, moves, merges, requests, checkpoints, reviews, clearing, CLI, saves, completion | §4.3, §4.4, §5.1, §5.4, §5.7, §6, W1, W2, W3, W5, W6 | D129–D154 |

## Appendix D — Glossary

* **App-only property:** A property whose schema sets `storage: app`, persisted as append-only catalog events keyed by `(entity_id, key)` rather than written to Markdown (`4.3`, `5.1`).

* **Axis:** An ordered resolution path used to look up inherited property values; only the `structural` axis (block up to file root) is built (`5.1`, D27, D54).

* **Canonical block ID:** A `(device_id, local_counter)` identifier minted in the catalog that survives note edits, renames, and SQLite rebuilds (`4.5`, D1).

* **Catalog:** The append-only, per-device event log under `.notes-app/catalog/` that records durable app-owned identity, alias, property, schema, and migration events (`4.2`).

* **Constructor:** A schema's `x-notes.constructor` recipe defining target path template, initial properties, and Markdown skeleton for creating new notes or blocks (`5.9`).

* **Context slice:** A bounded, read-only, deterministic text packet about one note and its neighborhood, compiled by `notes context` from a declared spec (`W5`, D127).

* **Derivation rule:** A `[[derive]]` entry in `.notes-app/rules/*.toml` that computes a read-only virtual property from an expression (`6.2`, D29).

* **Entrypoint:** A named function of an extension, declared in its manifest as a `command`, `importer`, or `exporter`, that the host calls through `extension.invoke` (W4, D128).

* **Intrinsic file field:** One of the three read-only file metadata fields (`name`, `path`, `modified`) addressed as `{ "file": "<field>" }` without colliding with user property keys (`6.3`, D96, D97).

* **`LiveDoc`:** The per-session Comrak parse state maintained in the Rust core from incoming CodeMirror ChangeSets (`7.2`, D44).

* **Move value:** A journaled, revision-checked operation moving a property value between scopes or between Markdown and app storage within a single note (`5.1`, D52, D62).

* **Portable anchor:** An 8-character lowercase base32 `^block-id` derived deterministically from a block's fingerprint and written into Markdown by "Make portable" or block embedding (`5.6`, D4).

* **Promoted edge:** A virtual typed relation edge projected from an ordinary prose `[[wikilink]]` inside a scope matching a predicate's `promote` selector (`6.1`, D39).

* **Seed default:** A JSON Schema `default` value applied as a lowest-precedence read-only effective value when unasserted, and written to Markdown only by constructors (`5.2`, D34).

* **Session:** The single canonical editing state per open note (keyed by `vault_id` and note entity ID) shared across all panes and block mirrors (`7.2`).

* **`SourceOffsetMap`:** The immutable, per-revision mapping between CodeMirror UTF-16 code units and Rust UTF-8 byte offsets across LF, CRLF, and CR line endings (`5.4`, D8).

* **Write token:** An opaque marker accompanying app-initiated filesystem writes so the watcher ignores self-writes and never mistakes them for external edits (`4.7`, D38).