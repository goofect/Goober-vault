---
id: MASTER-PLAN
title: Goober-vault — Rulebook
status: active
supersedes: 3-hardened-rekey-status
date: 2026-12-21
revision: 4-rulebook
---

# Goober-vault: Rulebook

This file says what must be true of the app. Each rule has an ID, an approval, and a check that proves it is done. How a rule behaves in detail belongs in the topic specs, exact values belong in `docs/contracts/`, and what is built so far belongs in [status.md](status.md).

## Contents

- [The idea](#the-idea)
- [How to read a requirement](#how-to-read-a-requirement)
- [Invariants](#invariants)
- [Build order](#build-order)
- [Release gates](#release-gates)
- [Topics](#topics)
- [Deferred work](#deferred-work)
- [Glossary](#glossary)

---

## The idea

> **Goober-vault is a plain-Markdown notes app where links and properties can mean something.**

Write `depends_on:: [[Bravo]]` in a note, and the app treats it as a relation: Bravo shows it, views can use it, and a rule can follow it further. You choose every name. Your notes stay ordinary files.

It rests on three promises:

1. **Your files stay yours.** Notes remain readable in any Markdown editor, and everything else can be rebuilt or is stored beside them.
2. **Nothing is built in.** The app never decides your note types, property names, relations, or layout.
3. **Nothing is lost quietly.** Conflicts and errors are shown, never overwritten or hidden.

### Five things a user needs to know

| User-facing idea | What it does | What sits behind it |
| --- | --- | --- |
| **Notes** | Write, link, embed, and search | Editor, Live Preview, mirrors, block moves, drafts, undo |
| **Types** | Say what a kind of note contains | Schemas, constructors, task statuses, formulas, `[[derive]]` rules |
| **Relations** | Say what a link means | Predicates, qualifiers, inference, concepts and schemes |
| **Views** | See notes as a table, list, board, tree, or canvas | Saved views, view blocks, filters, lenses |
| **Workspace** | Arrange and style the app | Layouts, keymap, themes, visual rules, CSS |

"Ontology," "predicate," "facet," "assertion," and "epistemic lens" are internal words. They stay in the specs but leave the interface.

**Meaning is added in steps, and each step works without the next:**

1. Write a property or a typed link. It works immediately.
2. Choose "Define" on it. The app asks simple questions and writes the file.
3. Edit that file by hand, if you want full control.

The ontology is part of the notes app, not an add-on. There is no "Ontology Mode," no separate "Concept Manager," and no parallel set of panels. The app writes only what the user chose, and ships no starter content.

### What this app is not

- A hosted service or an account
- A database that happens to export Markdown
- A formal ontology editor
- A set of ready-made templates

### Trade-offs learned from existing tools

| Precedent | Lesson | Guardrail in this app |
| --- | --- | --- |
| **Logseq DB transition** | Dual writes between the live DB and Markdown files raced with external edits. As of May 2026, Logseq's Markdown Mirror was still one-way only. | **Markdown wins for prose and authored properties.** The sidecar `catalog` holds only IDs and opt-in app-only fields, and never shadows Markdown text. |
| **Obsidian Bases** | Dropping inline/block parsing made views near-instant on huge vaults. | File-root views read fast materialized `cache_` tables. Inline/block parsing stays bounded and incremental, and never blocks saves. |
| **Dataview / Datacore** | Heavy in-note JS queries hurt responsiveness and stalled releases (`0.5.70` in Apr 2025; Datacore `v0.1.29` in Mar 2026). | A bounded Rust expression language with hard per-cell scan limits. Core views run no runtime JS queries. |
| **Anytype and Tana** | Encrypted Protobuf or proprietary graph stores enable rich types and CRDTs, but give up plain-text sovereignty and clean Markdown round-trips. | Plain Markdown and optional `.notes-app/` declarations stay human-readable and Git-diffable, even if every app database is deleted. |
| **SilverBullet** | Embedded `${lua}` runtime expressions tie note readability to one engine and block native C libraries such as LPeg. | Executable queries live only in fenced `view` blocks or `.notes-app/views/*.json`. Notes stay portable Markdown. |

---

## How to read a requirement

A requirement looks like this:

```markdown
#### REQ-ONT-01: Typed links work without setup

A property whose value is a `[[link]]` MUST be stored as a relation under its own name, declared or not.

- **Done when:** `undeclared_typed_links_are_relations_in_a_plain_vault` passes.
- **Approval:** approved
- **Detail:** [Undeclared relations](spec/ontology-and-relations.md#undeclared-relations)
```

- **One rule per ID.** IDs are `REQ-<topic>-<number>`, using the topic codes under [Topics](#topics). They are never renumbered or reused. Take the next free number in the topic.
- **`INV-*` IDs stay** as they are.
- **MUST** is required, **SHOULD** allows a recorded exception, and **MAY** is optional.
- **Done when** names a check: an existing test, a test to write, a release gate, or a manual step.
- **Approval** is `approved`, `provisional`, `gated by <gate>`, or `deferred`. Agents build only `approved` and `provisional` rules.
- **Basis** (optional) names the invariant behind the rule. **Detail** (optional) links to the topic spec section that explains it.
- **Cite IDs, never section numbers.**

Every requirement has one row in [status.md](status.md), in one of four states:

| State | Meaning |
| --- | --- |
| `verified` | Built, and the named check passes |
| `built` | Built, but the named check is missing, or manual and not yet run |
| `not built` | Approved work that remains |
| `waiting` | Gated or deferred |

`node tools/check-spec.mjs` checks these rules, and `node tools/work.mjs check` runs it.

### Where each fact lives

Every fact has exactly one home.

| File | Holds | Never holds |
| --- | --- | --- |
| This rulebook | Purpose, invariants, requirements, build order, release gates, glossary | Status, SQL, long explanations |
| `docs/spec/<topic>.md` (topic specs) | How it behaves: formats, edge cases, examples | New rules, or rules restated in other words |
| [`docs/contracts/`](contracts/) | Exact values: schema, defaults, expression grammar | Reasons |
| [`docs/status.md`](status.md) | What is built, for each ID | Requirements |

If two files disagree, contracts win on exact values, and this rulebook wins on everything else. The disagreement itself is a bug to report.

Other documents: `docs/architecture.md` (the code as it is), and the companion specifications `docs/free-form-css.md` and `docs/encyclopedia-library.md`.

---

## Invariants

### Storage and portability

- **INV-PORT-01: Markdown is portable truth.** Note content, authored `^block-id` anchors, and portable properties (`frontmatter`, `key:: value`, inline spans, nested child qualifiers) stay readable in plain Markdown tools.
- **INV-DIR-01: `.notes-app/` is the sole app directory inside a vault.** The indexer ignores all other hidden directories. There is no `.vault/` directory and no special-cased third-party tool directory.
- **INV-IDX-01: SQLite is derived, per-user, outside the vault, and deletable.** Note and block IDs are minted in the catalog and projected into SQLite. Rebuilding the index never changes an identity.
- **INV-IDX-02: Hardened SQLite floor.** At startup and in CI, every app-owned SQLite DB asserts that runtime `SELECT sqlite_version()` is `>= 3.54.1` (target `3.55.0`). This refuses `< 3.54.0`, `3.52.x`, and `3.54.0`.

### Core and parsing

- **INV-PARSE-01: Comrak is authoritative; Lezer is presentation-only.** Core, indexing, and slice-split validation share the exact Comrak version and options. `@lezer/markdown` never supplies indexed ranges.
- **INV-CORE-01: Rust owns structure, validation, inference, formulas, and patching.** The UI and CLI never send raw SQL or formula strings for execution. They send typed specs, IDs, and revisions.
- **INV-OFFSET-01: One offset boundary.** All UTF-16 ↔ UTF-8 and line-ending conversions go through `SourceOffsetMap`. No UI module performs byte arithmetic.

### Safety and conflicts

- **INV-SAFE-01: Never silently merge, overwrite, crash, or truncate.** Stale revisions conflict. Malformed property JSON produces `malformed_value` and never crashes a query. A breached limit yields a diagnostic and `null` (or a view error), never a partial result.
- **INV-CONFLICT-01: Never mask conflicts behind `'valid'`.** Combining modes (`union`, `intersect`, `min`, `max`) and `override` must surface `storage_conflict`, `duplicate_conflict`, `malformed_value`, `type_conflict`, and `invalid_type` explicitly. They never return an ancestor value stamped `'valid'`.
- **INV-ANCHOR-01: No ordinal-based durable keys.** Catalog qualifiers and external references never attach to hashes derived from bare sibling ordinals (`src|pred|tgt|ordinal`). Those keys break when an item is inserted above a relation. A rank among identical blocks is such an ordinal. A block position is a key only inside one exact, hashed text.

### Sync

- **INV-SYNC-01: Synced and device-local data stay separate.**
  - *Synced:* vault `.md` files and `.notes-app/`.
  - *Device-local:* `index.sqlite`, `drafts.sqlite`, `device.json` and the marker that detects a copy of it, `unbound-identities.json`, `sync.json`, journals, `contexts-cache/`, `library/`, `vocab/`, `extensions-enabled.json`, `dismissed-reviews.json`, and `workspace-state.json`.
- **INV-SYNC-02: Eviction and conflict copies never delete or abort.**
  - Cloud-placeholder and dataless files hydrate on demand with bounded concurrency, and never trigger deletions.
  - Sync conflict copies (`conflicted copy`, `.sync-conflict-*`, `ops-2.jsonl`) are logged and surfaced. They never abort workspace open.
  - Temp namespaces (`.syncthing.*`, `~syncthing~`) are ignored.

### Openness, platforms, and authority

- **INV-PROG-01: Progressive enhancement.** Native window materials, CSS `@scope`, anchor positioning, view transitions, and WebGPU are enhancements. Correctness and readability never depend on them.
- **INV-OPEN-01: Declare, don't hardcode.** Core code names no note type, discipline, property, predicate, view, or panel. Only closed interop keys (`tags`, `aliases`) and read-only intrinsic file fields (`name`, `path`, `modified`) exist in code. Deleting every declared file leaves a working notes app.
- **INV-PLAT-01: Platform-scoped claims.** Every pass or spike result applies only to the OS and webview tested (macOS WKWebView, Windows WebView2, Linux WebKitGTK). Simulated IME counts as `partial`; `pass` requires physical-device CJK IME verification.
- **INV-SPEC-01: Spec versus code authority.** Vault and interop formats follow the spec. Internal implementation details follow the code, and the spec is updated to match.

---

## Build order

The order follows what a user meets first. The old stages and `W1`–`W8` described how to get everything built; they are kept as reference under [Topics](#topics).

1. **Typed links work without a file.** An undeclared `key:: [[Note]]` becomes a plain relation and appears on the other note under its name. It gets no inverse, chain, or checks until defined.
2. **Add any property from the inspector,** with or without a type.
3. **Define a relation or a type in the app.** The app writes `predicates.json` or the schema file, and hand edits keep working.
4. **Fill the everyday gaps:** pasted and dropped images, a note outline, and jump to note.
5. **Combine duplicates:**

   | Today | Becomes |
   | --- | --- |
   | `property_chain` and `[[derive_edge]]` | `[[derive_edge]]` only |
   | Schema `formula` and `[[derive]]` | One idea, "computed property" |
   | Theme tokens, visual rules, and free-form CSS | One idea, "Look," with three levels |
   | Layout maker and layout editor | The Layout editor, with its "Edit as JSON" button |
   | Problems panel, Conflicts panel, and separate rule and theme warnings | One Problems panel with filters; inline marks stay |
   | Graph view and canvas | "Canvas" |
   | `in_degree` | `in_degree_distinct` and `in_edge_count` |

6. **Return to the [deferred work](#deferred-work),** if real use calls for it.

---

## Release gates

Tests live in `fixtures/` and CI.

### Mandatory release gates

A failure in any of these four gates blocks the merge.

1. **SQLite version and Cargo gate.** Assert runtime `SELECT sqlite_version() >= 3.54.1` (target `3.55.0`), and reject `3.52.x` and `3.54.0`. Audit Cargo lockfiles for `libsqlite3-sys`, `rusqlite`, `sqlx-sqlite`, `matrix-sdk-sqlite`, and `sqlcipher-src` pins.
2. **Property-based SQLite oracle fuzzing.** Fuzz:
   - Cycles, self-edges, and cross-file `parent_id`.
   - Duplicate and storage conflicts.
   - Malformed JSON, `NULL` lists, and mixed JSON types (`1`, `1.0`, `true`, `"1"`, `null`, objects).
   - Mixed `number`/`date` extremes and integers above `2^53`.
   - `catalog` qualifier survival across edge rebuilds, and list reordering above relations.
3. **Sync and eviction resilience fuzzing.** Inject `.sync-conflict-*`, `conflicted copy`, `ops-2.jsonl`, `.syncthing.*`, `~syncthing~`, 0-byte stubs, and APFS/Windows dataless placeholders into test vaults. Verify that startup never aborts and history never vanishes.
4. **Physical-device CJK IME gate.** Before expanding block-replacement widgets, verify Pinyin/Hangul composition, blur during composition, Hangul toggle, and block-widget drag-selection flicker on physical WKWebView, WebKitGTK, and WebView2 builds.

### Dual-Authority Gate

This gate must pass before Phase O2 introduces catalog qualifiers.

- **Before the gate:** Ship Stages 0–2 with Markdown strictly authoritative for content, properties, and child-bullet qualifiers. Use `catalog` only for minted IDs and opt-in, schema-declared `storage: app` properties.
- **To pass the gate:** The qualifier `CHECK` constraints, the edge-rebuild survival test, and anchor/content `assertion_key` reorder tests must pass and prove zero drift in live use. Only then widen `catalog`-backed qualifiers on `relation_edges`.

### Verification by subsystem

Each topic's checks are in the "Done when" lines of its requirements.

---

## Topics

Add a requirement directly under its topic heading.

| Code | Topic | Topic spec |
| --- | --- | --- |
| `STO` | Storage and sync | [`docs/spec/storage-and-sync.md`](spec/storage-and-sync.md) |
| `IDN` | Identity and catalog | [`docs/spec/identity-and-catalog.md`](spec/identity-and-catalog.md) |
| `RET` | Device retirement | [`docs/spec/device-retirement.md`](spec/device-retirement.md) |
| `PAT` | Patching and moves | [`docs/spec/patching-and-moves.md`](spec/patching-and-moves.md) |
| `PRP` | Properties and schemas | [`docs/spec/properties-and-schemas.md`](spec/properties-and-schemas.md) |
| `ONT` | Ontology and relations | [`docs/spec/ontology-and-relations.md`](spec/ontology-and-relations.md) |
| `VUE` | Queries and views | [`docs/spec/queries-and-views.md`](spec/queries-and-views.md) |
| `EDT` | Editor and inspector | [`docs/spec/editor-and-inspector.md`](spec/editor-and-inspector.md) |
| `WRK` | Workbench and styling | [`docs/spec/workbench-and-styling.md`](spec/workbench-and-styling.md) |
| `EXT` | Extensions and CLI | [`docs/spec/extensions-and-cli.md`](spec/extensions-and-cli.md) |
| `COL` | Canvas and collaboration | [`docs/spec/canvas-and-collaboration.md`](spec/canvas-and-collaboration.md) |
| `LIB` | Encyclopedia Library | [`docs/encyclopedia-library.md`](encyclopedia-library.md) |

### STO: Storage and sync

#### REQ-STO-01: Databases stay outside the vault and off network drives

The app's SQLite databases (`index.sqlite`, `drafts.sqlite`) MUST be kept in a local, non-roaming app-data folder or a local folder the person chose, never inside the vault and never on a network, UNC, or remote drive.

- **Done when:** `the_index_must_not_live_inside_the_vault`, `writable_index_and_draft_paths_are_derived_outside_the_vault` and `classifies_network_and_fuse_filesystems` pass, and `storage_detection_platform_probe` passes against a network mount.
- **Approval:** approved
- **Basis:** INV-IDX-01
- **Detail:** [Storage and sync](spec/storage-and-sync.md#where-the-databases-live)

#### REQ-STO-02: Databases stay out of synced folders

The app's SQLite databases MUST NOT be kept inside a sync-managed folder.

- **Done when:** `declared_sync_root_is_reported_by_session_startup` passes.
- **Approval:** approved
- **Detail:** [Storage and sync](spec/storage-and-sync.md#where-the-databases-live)

#### REQ-STO-03: The SQLite version floor

Every app-owned SQLite database MUST check at startup, and CI MUST check, that `SELECT sqlite_version()` is at least `3.54.1`, refusing `3.52.x` and `3.54.0`. The lockfile MUST hold one SQLite binding at the required versions.

- **Done when:** `sqlite_version_policy_requires_3_54_1_or_later`, `linked_bundled_sqlite_meets_the_wal_reset_floor`, `the_bundled_sqlite_meets_the_version_rule`, `the_lockfile_has_one_sqlite_binding_at_the_required_versions` pass.
- **Approval:** approved
- **Basis:** INV-IDX-02
- **Detail:** [Storage and sync](spec/storage-and-sync.md#sqlite-versions)

#### REQ-STO-04: Safe connection settings

`index.sqlite` MUST use WAL with `synchronous = NORMAL`, `drafts.sqlite` MUST use WAL with `synchronous = FULL`, and every connection MUST set `foreign_keys = ON`.

- **Done when:** `index_and_reader_connections_use_the_safe_sqlite_profile`, `draft_store_uses_the_supported_sqlite_floor_and_safe_profile` pass.
- **Approval:** approved

#### REQ-STO-05: One writer, separate readers

Index writes MUST go through one writer thread, reads MUST use a separate read-only connection, and parallel parsing MUST give the same result as parsing one note at a time.

- **Done when:** `one_writer_takes_saves_from_many_threads_while_readers_search`, `reader_connection_cannot_write`, `parallel_indexing_matches_parsing_one_note_at_a_time` pass.
- **Approval:** approved

#### REQ-STO-06: Saves do not wait for indexing

A save made while a 10,000-note index pass is running MUST finish before indexing ends.

- **Done when:** `save_completes_while_a_large_vault_index_pass_is_active` passes.
- **Approval:** approved

#### REQ-STO-07: The index rebuilds atomically

A change of index schema version, or a damaged index, MUST rebuild into a temporary file and swap it in, clearing stale `-wal` and `-shm` files. Readers keep the old index until then, and `drafts.sqlite` is not touched.

- **Done when:** `a_rebuild_swaps_a_finished_file_in_and_clears_stale_sidecars`, `a_schema_version_mismatch_drops_the_derived_index_and_rebuilds`, `a_damaged_index_is_rebuilt`, `readers_see_the_old_index_until_a_rebuild_commits` pass.
- **Approval:** provisional
- **Detail:** [Storage and sync](spec/storage-and-sync.md#rebuilding-the-index)

#### REQ-STO-08: Paths that differ only by case still index

The index MUST keep a lower-cased form of each path, indexed and not unique, so paths that differ only by case index without failing.

- **Done when:** `paths_that_differ_only_by_case_index_cleanly_and_share_a_fold` passes.
- **Approval:** provisional
- **Detail:** [Storage and sync](spec/storage-and-sync.md#rebuilding-the-index)

#### REQ-STO-09: No usable folder means read-only

When the default app-data folder is remote or unwritable, the app MUST ask once per session for a local folder and, without one, open the vault read-only with an in-memory database.

- **Done when:** `a_read_only_vault_has_an_in_memory_index_and_writes_nothing` passes, and the folder-prompt tests in `app/src/state/vault.test.ts` pass.
- **Approval:** approved
- **Detail:** [Storage and sync](spec/storage-and-sync.md#read-only-sessions)

#### REQ-STO-10: Read-only sessions stay current

A read-only session MUST keep running the watcher and incremental parser against an in-memory database, and MUST NOT write to disk or to the vault. The file tree and the note title MUST NOT offer a change there.

- **Done when:** `a_read_only_vault_stays_current_and_refresh_rescans`, `a_read_only_vault_has_an_in_memory_index_and_writes_nothing` pass, and `file-tree/readOnly.test.tsx` and `NoteView.readOnly.test.tsx` pass.
- **Approval:** approved
- **Detail:** [Storage and sync](spec/storage-and-sync.md#read-only-sessions)

#### REQ-STO-11: Revision checks guard writes

Every write to a note MUST check the revision it was read at. Advisory locks are best effort and MUST NOT be the only guard.

- **Done when:** `save_is_compare_and_swap`, `d151_save_conflicts_when_another_writer_holds_the_note_file_lock` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Storage and sync](spec/storage-and-sync.md#locks)

#### REQ-STO-12: The app recognizes its own writes

Writes the app makes MUST carry a write token, so the watcher tells them apart from external edits.

- **Done when:** `token_matches_only_the_issued_bytes`, `deletion_token_matches_only_an_absent_path`, `app_saves_are_reported_as_saves_not_external_changes`, `a_settings_file_the_app_creates_is_not_reported_as_an_outside_change` pass.
- **Approval:** approved

#### REQ-STO-13: Eviction is not deletion

A cloud-evicted or placeholder file MUST be detected from platform attributes before it is read and treated as unavailable. It MUST NOT be treated as deleted until the platform confirms the path is gone.

- **Done when:** `reading_an_unavailable_note_keeps_its_indexed_blocks`, `rebuilding_with_an_unavailable_note_keeps_its_effective_cache_and_block_identity`, `unavailable_source_note_does_not_become_a_relink_review` pass, as does release gate 3.
- **Approval:** approved
- **Basis:** INV-SYNC-02
- **Detail:** [Storage and sync](spec/storage-and-sync.md#cloud-placeholders)

#### REQ-STO-14: Placeholders hydrate without hanging

Placeholder files MUST hydrate on demand with bounded concurrency and visible progress.

- **Done when:** `active_download_is_visible_as_a_diagnostic` and `hydration_worker_pool_keeps_bulk_reads_within_its_concurrency_limit` pass.
- **Approval:** approved
- **Basis:** INV-SYNC-02
- **Detail:** [Storage and sync](spec/storage-and-sync.md#cloud-placeholders)

#### REQ-STO-15: A note that empties itself is flagged

A suspicious 0-byte overwrite MUST be flagged, without silently wiping the note's index history.

- **Done when:** `a_note_emptied_from_outside_is_flagged_until_it_has_text_again` passes.
- **Approval:** approved
- **Detail:** [Storage and sync](spec/storage-and-sync.md#cloud-placeholders)

#### REQ-STO-16: Two sync tools on one vault are reported

A vault under a cloud-sync root that also carries another sync tool's marker, such as `.stfolder`, MUST get a first-run warning.

- **Done when:** `layered_cloud_and_syncthing_roots_produce_a_vault_warning`, `finds_markers_known_roots_and_dropbox_configuration` pass.
- **Approval:** approved

#### REQ-STO-17: Conflict copies never block an open

Conflict copies and unrecognized files MUST NOT stop a vault from opening: they are skipped or flagged and left in place. Syncthing temporary names (`.syncthing.*`, `~syncthing~`) MUST be ignored.

- **Done when:** `any_subset_of_artifacts_is_survivable`, `conflict_copies_are_flagged_and_left_in_place`, `conflict_copies_need_an_original_beside_them_and_case_collisions_are_flagged` pass, as does release gate 3.
- **Approval:** approved
- **Basis:** INV-SYNC-02
- **Detail:** [Storage and sync](spec/storage-and-sync.md#conflict-copies)

#### REQ-STO-18: Sync settings are the person's own

The device-local `sync.json` MUST hold the declared sync roots, custom conflict-copy patterns, and any custom app-data folder, and conflict-copy detection MUST be extensible through it.

- **Done when:** `sync_settings_declare_roots_and_add_or_remove_conflict_patterns`, `sync_settings_reload_when_the_file_changes`, `remembering_the_index_folder_keeps_other_keys_and_never_replaces_a_broken_file` pass.
- **Approval:** approved
- **Detail:** [Storage and sync](spec/storage-and-sync.md#syncjson)

#### REQ-STO-19: Network vaults open with care

A vault on a network, UNC, or remote drive MUST be allowed, with a warning, and read through the cautious placeholder and timeout path.

- **Done when:** `classifies_network_and_fuse_filesystems` and `recognizes_unc_paths_and_drive_letters` pass, and `storage_detection_platform_probe` passes against a network mount.
- **Approval:** approved

#### REQ-STO-20: Import never changes or overwrites

Import MUST leave its source unchanged, verify copies with BLAKE3, skip symlinks, and never overwrite.

- **Done when:** `import_and_export_leave_the_source_untouched`, `import_preserves_hidden_files_and_never_follows_symlinks_or_overwrites`, `a_copy_that_fails_verification_is_reported_and_not_left_behind` pass.
- **Approval:** approved
- **Detail:** [Storage and sync](spec/storage-and-sync.md#import-export-and-backup)

#### REQ-STO-21: Export is plain Markdown

Export MUST write plain Markdown and leave out `.notes-app/`.

- **Done when:** `obsidian_export_excludes_app_data_and_backup_verifies_manifest` passes.
- **Approval:** approved
- **Basis:** INV-PORT-01
- **Detail:** [Storage and sync](spec/storage-and-sync.md#import-export-and-backup)

#### REQ-STO-22: Backups are verified and leave device state behind

A workspace backup MUST be verified with BLAKE3 and MUST leave out device-local files, except a `drafts.sqlite` snapshot the person opts into.

- **Done when:** `default_workspace_backup_covers_every_declared_app_data_area`, `draft_snapshot_is_off_by_default_listed_with_the_vault_and_verified`, `a_backup_that_fails_verification_is_an_error` pass.
- **Approval:** approved
- **Detail:** [Storage and sync](spec/storage-and-sync.md#import-export-and-backup)

#### REQ-STO-23: Offline Syncthing damage is warned about

The app MUST warn when edits made on offline Syncthing devices may have corrupted metadata spread across several files.

- **Done when:** `syncthing_conflict_copies_among_app_files_are_warned_about` passes.
- **Approval:** approved
- **Detail:** [Storage and sync](spec/storage-and-sync.md#conflict-copies)

#### REQ-STO-24: macOS does not materialize files by accident

On macOS the app MUST set `IOPOL_MATERIALIZE_DATALESS_FILES_OFF` and handle `EDEADLK` cleanly.

- **Done when:** A manual check on macOS reads a dataless file and nothing downloads until asked.
- **Approval:** approved
- **Detail:** [Storage and sync](spec/storage-and-sync.md#cloud-placeholders)

#### REQ-STO-25: The live index is built from the contract

The app MUST create its live index from `docs/contracts/schema.sql`, and indexing MUST NOT add to or change that schema.

- **Done when:** `the_index_the_app_builds_is_the_contract_schema` passes.
- **Approval:** approved

#### REQ-STO-26: Rename and undo stay inside the vault

A rename or move, and its undo, MUST refuse a source or destination that goes through a symlinked folder, changing nothing, and no link rewrite MUST be written through one.

- **Done when:** `a_rename_into_a_linked_folder_is_refused_and_changes_nothing`, `a_rename_out_of_a_folder_that_became_a_link_is_refused`, `undo_is_refused_when_the_old_folder_became_a_link`, `undo_is_refused_when_what_moved_is_now_behind_a_link`, `finishing_or_undoing_a_rename_never_rewrites_through_a_linked_folder` pass.
- **Approval:** approved

#### REQ-STO-27: Deleted files stay in the vault

When `.trash` is a symbolic link, deleting MUST be refused with nothing moved.

- **Done when:** `trash_refuses_a_linked_trash_folder_and_deletes_nothing` passes.
- **Approval:** approved

#### REQ-STO-28: A linked app folder is never written

When `.notes-app` is a symbolic link, opening the vault to write and recreating its identity MUST be refused before anything is written through the link.

- **Done when:** `a_linked_app_folder_is_refused_before_anything_is_written_through_it` passes.
- **Approval:** approved

#### REQ-STO-29: A read-only file is never rewritten

A file whose permissions do not allow this user to change it, or whose read-only attribute is set, MUST NOT be rewritten. A read-only note MUST open read-only, and an operation that would change one MUST be refused, or MUST skip that note and report it.

- **Done when:** `a_read_only_note_opens_read_only_and_refuses_every_write`, `a_rename_leaves_links_in_a_read_only_note_and_lists_it`, `a_block_move_or_extract_from_a_read_only_note_writes_nothing`, `a_migration_skips_a_read_only_note`, `a_note_this_user_cannot_write_is_refused_although_others_can` pass.
- **Approval:** approved

#### REQ-STO-30: Deleted files can be brought back

The app MUST list what is in the vault's `.trash` folder, whoever put it there, and MUST be able to move each thing back to the folder and name it had, making the folder again if it is gone. Restoring MUST NOT replace a file: a taken name gets a number. A thing whose place is not known, or can no longer hold it, MUST go to the top of the vault, and the app MUST say where it went. App values and block identities MUST come back with a note. Right after a delete the app MUST offer to undo it. The list MUST be a panel kind that a layout can hold, and a command MUST open it without one. A read-only vault MUST only list.

- **Done when:** `restore_puts_things_back_where_they_were`, `restore_never_replaces_a_file`, `restore_goes_to_the_top_when_the_old_place_is_unknown_or_unusable`, `restore_does_not_believe_a_place_outside_the_vault`, `restoring_brings_app_values_back_with_the_note` and `TrashPanel.test.tsx` pass, and a note is deleted and brought back in the running app.
- **Approval:** provisional
- **Basis:** INV-SAFE-01, INV-OPEN-01
- **Detail:** [Storage and sync](spec/storage-and-sync.md#the-trash)

### IDN: Identity and catalog

#### REQ-IDN-01: A vault keeps its identity when moved

The vault's identity MUST be `{ "vault_id": "<id>" }` in `.notes-app/vault.json`, and device-local state MUST be keyed by it, not by the folder path.

- **Done when:** `first_open_mints_an_id_and_later_opens_read_it`, `a_moved_vault_keeps_its_id_without_asking`, `a_moved_vault_reuses_its_index_and_stores` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#vault-identity)

#### REQ-IDN-02: A broken identity opens read-only

An invalid or unwritable `vault.json` MUST force a read-only open with a banner offering "Back up and recreate".

- **Done when:** `a_broken_identity_file_is_preserved_and_writable_identity_is_refused`, `backup_and_recreate_preserves_the_invalid_file_before_writing_a_new_id`, `a_writable_open_with_an_invalid_identity_falls_back_to_read_only_and_offers_recovery` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#vault-identity)

#### REQ-IDN-03: Headings carry no anchors

The app MUST NOT write a `^block-id` anchor onto a heading. A heading is addressed by its heading path in Markdown and by catalog ID inside the app.

- **Done when:** `portable_anchor_placement_matches_block_kinds`, `anchors_list_headings_and_block_ids` pass.
- **Approval:** approved

#### REQ-IDN-04: Moves made outside the app are confirmed

A rename, or a move to another note, made outside the app MUST NOT be healed silently. The app proposes candidates for the person to confirm, and confirming a note rename restores all its block IDs. Changes inside one note follow REQ-IDN-20.

- **Done when:** `external_note_move_keeps_values_orphaned_until_unique_relink_confirmation`, `external_anchor_move_is_suggested_then_keeps_id_after_confirmation`, `pinned_note_identity_follows_in_app_rename_and_does_not_guess_external_moves`, `confirming_a_note_rename_restores_every_block_id`, `a_renamed_and_edited_note_is_offered_by_its_recorded_blocks`, `a_file_put_where_a_renamed_note_was_takes_nothing`, `swapped_file_names_offer_each_note_where_its_text_went`, `a_canvas_card_follows_a_confirmed_note_rename` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#reviews)

#### REQ-IDN-05: IDs are random and carried forward

Every new note ID, block ID and catalog event ID MUST be a random UUIDv4, which says nothing about a device, path or content. A block ID MUST be carried from one recorded revision of a note to the next, through edits in the app, edits outside it that REQ-IDN-20 decides, and index rebuilds. IDs minted earlier MUST stay valid as opaque strings.

- **Done when:** `block_ids_survive_reopen_and_aliases_resolve_transitively`, `app_edits_keep_generated_ids_for_the_changed_block`, `block_identity_path_tracks_an_in_app_note_rename`, `ids_minted_as_device_and_counter_are_read_beside_new_ones` pass.
- **Approval:** approved
- **Basis:** INV-ANCHOR-01
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#identifiers)

#### REQ-IDN-06: IDs never contain a pipe

A `|` MUST NOT be accepted in a `file_id` or `block_id`, whether this device writes it or reads it from a synced event.

- **Done when:** `an_id_holding_a_pipe_is_refused_from_a_write_and_from_sync` passes.
- **Approval:** approved

#### REQ-IDN-07: Aliases resolve in one step

On `alias.add`, block aliases MUST resolve to the canonical ID in one hop. An alias MUST join two stored IDs, never a temporary handle.

- **Done when:** `a_chain_of_aliases_is_listed_in_one_step`, `an_alias_never_starts_from_a_temporary_handle` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#competing-ids)

#### REQ-IDN-08: One event file per event in synced folders

Inside a detected or declared sync folder the catalog MUST write one immutable file per event. Segments MUST stay off synced folders until a provider passes every scenario in `docs/spec/storage-and-sync.md`.

- **Done when:** `a_vault_inside_a_declared_sync_root_keeps_one_file_per_event`, `segment_writer_appends_hashed_lines_and_rolls_over_every_500_events`, `segment_writer_rolls_over_before_a_line_would_pass_one_mebibyte` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#catalog-layout)

#### REQ-IDN-09: Checkpoints are ordered by causality

A device MUST write a checkpoint after 1,000 events or 16 MiB, and checkpoints MUST be ordered by vector-clock dominance, never by wall time.

- **Done when:** `a_device_checkpoints_after_a_thousand_events_or_sixteen_mebibytes`, `incomparable_checkpoints_merge_their_resolved_state` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#catalog-layout)

#### REQ-IDN-10: A cut-off catalog halts cleanly

A truncated segment or a gap in a device's sequence MUST stop at that point and report it, holding later events, without failing the open.

- **Done when:** `catalog_reader_stops_at_a_bad_or_unterminated_segment_line`, `sequence_gaps_hold_later_events_and_pause_local_writes_until_repaired` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#catalog-layout)

#### REQ-IDN-11: Repeated events apply once

A catalog event that is ingested again MUST be applied once, told apart by its event ID. Two different events with one device and sequence MUST both be applied and reported.

- **Done when:** `a_duplicated_event_file_applies_once`, `two_events_with_one_sequence_both_apply_and_are_reported` and `a_fork_no_checkpoint_covers_is_still_read_and_kept` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#catalog-layout)

#### REQ-IDN-12: A recreated note is a new note

A note the app deleted or watched disappear, and later recreated at the same path, MUST get a new identity, and the old app-only values MUST be kept, orphaned, for review. A note with app data in which no recorded block remains, changed while the app was closed, MUST also be treated as new, with the old identity offered for relinking.

- **Done when:** `recreated_note_at_same_path_gets_new_identity_and_keeps_old_values_for_review`, `recreated_note_is_a_review_candidate_even_when_its_content_changed`, `a_note_wholly_replaced_while_closed_is_a_new_note`, `an_edited_note_is_still_itself_after_a_restart` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#reviews)

#### REQ-IDN-13: An app value on a block mints its ID

Writing an app-only value on a block MUST mint a catalog ID for it first.

- **Done when:** `block_app_property_mints_identity_and_stays_with_it_after_reinsert`, `racing_block_app_property_writes_mint_once_and_conflict_on_the_second_write` pass.
- **Approval:** approved

#### REQ-IDN-14: Orphans are reviews that persist

Orphaned blocks and unmatched notes MUST show as reviews in `diagnostics`, computed on each device, and dismissals MUST persist across restarts. A review MUST be raised only for an ID that carries something, such as an app value or a canvas card, and MUST show the old excerpt and the candidates, those in the same note first.

- **Done when:** `block_identity_reviews_survive_restart_and_dismissal_tracks_candidates`, `note_identity_reviews_survive_restart_and_match_dismissed_candidate_sets`, `a_rewritten_block_shows_its_old_text_and_can_be_relinked`, `candidates_in_the_same_note_come_first`, `a_block_that_carries_nothing_raises_no_review`, `a_block_that_only_a_canvas_card_holds_raises_a_review`, `a_short_common_line_is_not_offered_as_moved_to_another_note`, `a_dismissed_review_stays_dismissed_after_an_unrelated_edit` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#reviews)

#### REQ-IDN-15: An interrupted rename finishes the same way

A rename finished when the vault opens MUST move identities exactly as one finished during the session.

- **Done when:** `a_rename_finished_at_open_moves_identities_like_one_finished_in_session` passes.
- **Approval:** approved

#### REQ-IDN-16: Undoing a first write removes the value

Undoing the first write of an app value MUST record `remove`, not an empty value.

- **Done when:** `undoing_the_first_write_of_an_app_value_records_a_removal` passes.
- **Approval:** approved

#### REQ-IDN-17: Competing identities are linked, visibly

Two IDs that claim one block of one revision MUST be linked by a reversible `same_as` record that the person can see and undo. Values under both MUST be kept, and two different values for one key MUST surface as a conflict. A block move MUST NOT link two IDs.

- **Done when:** `two_ids_for_one_block_are_joined_and_every_device_shows_the_smaller`, `different_values_under_joined_ids_surface_as_a_conflict`, `a_join_can_be_undone_and_is_not_made_again`, `a_join_undone_after_compaction_still_has_both_values`, `a_block_moved_in_front_of_an_identical_one_takes_nothing_from_it` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#competing-ids)

#### REQ-IDN-18: Not finding something is not deleting it

A device MUST NOT write a synced record that a note or block is gone unless the app deleted it or watched a file it had indexed disappear. A block the app cannot find is unbound on that device only, and no absence removes a recorded binding.

- **Done when:** `a_catalog_that_arrives_before_its_note_loses_nothing`, `a_catalog_that_arrives_before_an_edit_keeps_the_block_bound` and `a_value_set_on_retyped_text_reaches_the_other_device` pass.
- **Approval:** approved
- **Basis:** INV-SYNC-02
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#absence)

#### REQ-IDN-19: A recorded revision restores its IDs

For a note with block IDs, the catalog MUST record each saved revision: a hash of the exact text, the records it came from, how it was made, and for each ID its block position, any anchor and an excerpt of at most 120 characters. A note whose text equals a recorded revision MUST get exactly those bindings, after a rebuild, an undo or a sync. A checkpoint MAY drop all but the newest 20 records of a note.

- **Done when:** `a_note_put_back_to_a_recorded_text_gets_its_ids_again`, `a_text_put_back_while_the_app_was_closed_gets_its_ids_again`, `an_index_rebuild_finds_the_recorded_ids`, `a_saved_text_is_recorded_once_with_a_short_excerpt` pass.
- **Approval:** approved
- **Basis:** INV-IDX-01
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#revision-records)

#### REQ-IDN-20: Only a forced match happens without asking

Without asking, the app MUST re-attach a block ID only when the text equals a recorded revision, an authored `^anchor` unique in the note matches, a whole section or list item with children is unchanged and unique before and after, every longest alignment of the old and new blocks pairs the same two, or an edit made in the app left part of the block's text. Anything else, including rewritten text, splits, merges, interchangeable twins and moves to another note outside the app, MUST be a review.

- **Done when:** `one_longest_alignment_keeps_its_pairs`, `identical_blocks_ask_when_the_answer_could_be_either`, `a_whole_unique_section_or_item_keeps_its_ids_wherever_it_went`, `an_authored_anchor_keeps_its_block_through_a_rewrite_or_a_move`, `rewritten_split_merged_and_swapped_text_asks`, `a_value_follows_the_one_block_it_can_have_been`, `a_value_waits_for_a_person_when_two_blocks_could_hold_it`, `an_edit_typed_in_the_app_keeps_the_ids_of_the_text_it_left`, `a_save_without_editor_ranges_keeps_only_what_the_text_decides` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#matching)

#### REQ-IDN-21: One path comparison form

Every identity lookup MUST compare paths in one Unicode form. Two files on disk whose names differ only in that form MUST stay two notes.

- **Done when:** `files_that_differ_only_by_unicode_form_open_and_stay_two_notes`, `a_block_of_a_decomposed_file_name_takes_an_app_value`, `a_rename_between_unicode_forms_keeps_the_note` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#paths)

#### REQ-IDN-22: Identity data never blocks opening

Competing, duplicated or damaged identity records MUST NOT stop a vault from opening. They MUST be reported as diagnostics.

- **Done when:** `a_vault_opens_after_two_devices_named_one_block`, `files_that_differ_only_by_unicode_form_open_and_stay_two_notes`, `a_reused_path_does_not_collide_with_the_note_renamed_from_it`, `a_torn_device_state_is_set_aside_and_loses_no_event`, `a_duplicated_event_file_applies_once` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#competing-ids)

#### REQ-IDN-23: A copied device cannot repeat an ID

A copied, restored or torn device state MUST NOT let two writers issue one ID or lose events. Event files MUST be named so that two different events never share a name. A device that finds its state copied MUST take a new device ID, and MUST set a torn state file aside.

- **Done when:** `a_copied_device_folder_takes_a_new_id`, `a_device_state_restored_from_a_backup_starts_a_new_device_and_asks_before_retiring`, `a_torn_device_state_is_set_aside_and_loses_no_event`, `a_device_that_finds_its_own_events_forked_takes_a_new_id` pass.
- **Approval:** approved
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#device-state)

#### REQ-IDN-24: Temporary handles expire

A handle for a block with no stored ID MUST be tied to the revision it was read from, refused once that revision is gone, and never stored as an alias or a durable key.

- **Done when:** `a_temporary_handle_is_refused_once_its_note_changes` passes.
- **Approval:** approved
- **Basis:** INV-ANCHOR-01
- **Detail:** [Identity and catalog](spec/identity-and-catalog.md#temporary-handles)

### RET: Device retirement

#### REQ-RET-01: Retiring a device needs a yes

Any device MAY retire another device, and only after the person confirms. An unconfirmed call does nothing.

- **Done when:** `retired_devices_cannot_resume_with_their_old_identity` passes.
- **Approval:** approved
- **Detail:** [Device retirement](spec/device-retirement.md#retiring-a-device)

#### REQ-RET-02: Retirement cuts a device off

Events a retired device wrote after its recorded last sequence number MUST NOT be applied, and no checkpoint may cover them.

- **Done when:** `retired_devices_cannot_resume_with_their_old_identity`, `a_checkpoint_never_covers_what_a_retired_device_wrote_after_retirement`, `another_devices_checkpoint_does_not_make_post_retirement_events_prunable` pass.
- **Approval:** approved
- **Detail:** [Device retirement](spec/device-retirement.md#retiring-a-device)

#### REQ-RET-03: A retired device blocks no pruning

A retired device MUST NOT hold back pruning.

- **Done when:** `retiring_a_silent_device_lets_covered_events_be_pruned` passes.
- **Approval:** approved
- **Detail:** [Device retirement](spec/device-retirement.md#retiring-a-device)

#### REQ-RET-04: Checkpoints record retirements

A checkpoint MUST list each retirement it applied, with the last sequence seen, and a device MUST apply every retirement record in the vault before it compacts a checkpoint.

- **Done when:** `retirement_record_covered_by_checkpoint_clock_rejects_stale_checkpoint`, `checkpoint_does_not_apply_a_retirement_written_after_its_author_was_retired` pass.
- **Approval:** approved
- **Detail:** [Device retirement](spec/device-retirement.md#checkpoints-and-retirement)

#### REQ-RET-05: A checkpoint that misses a retirement is rejected

A loader that knows a retirement a checkpoint does not list MUST reject it with a diagnostic, and use the newest checkpoint that does list it or replay the event files. The one exception: when the rejected checkpoint covers no unlisted retired device beyond its cut-off, and covers events that the accepted checkpoints and event files do not supply, it MUST be loaded, and it authorizes no pruning. Event files MUST be pruned only under a checkpoint listing every retirement the vault records.

- **Done when:** `stale_checkpoint_without_known_retirement_is_rejected_and_replayed`, `loader_keeps_newest_checkpoint_that_lists_every_known_retirement`, `concurrent_retirements_keep_values_already_pruned_into_a_checkpoint` pass.
- **Approval:** approved
- **Detail:** [Device retirement](spec/device-retirement.md#why-the-exception-is-safe)

#### REQ-RET-06: Incomparable checkpoints are both kept

When neither of two checkpoints dominates the other, both MUST be kept, block locations MUST be recomputed by replaying every `identity.transition` in causal order (vector clock, then device ID, then sequence), and covered event files MUST stay until a checkpoint that dominates both exists.

- **Done when:** `incomparable_checkpoints_replay_block_moves_in_both_load_orders`, `incomparable_checkpoints_keep_covered_events_until_a_common_checkpoint_exists` pass.
- **Approval:** approved
- **Detail:** [Device retirement](spec/device-retirement.md#incomparable-checkpoints)

#### REQ-RET-07: Pruning waits for every device

Covered event files MUST be pruned only when every registered, non-retired device has published `device.ack` for the checkpoint, it dominates every other known checkpoint, it lists every retirement, and it was not loaded under the exception in REQ-RET-05.

- **Done when:** `checkpoints_compact_state_and_wait_for_each_active_device_before_pruning`, `pruning_keeps_events_covered_by_an_incomparable_rejected_checkpoint` pass.
- **Approval:** approved
- **Detail:** [Device retirement](spec/device-retirement.md#incomparable-checkpoints)

#### REQ-RET-08: A returning device starts over

A retired device that returns MUST register a new device ID, load the newest checkpoint before publishing, and write its unpublished events to a local conflict report instead of publishing them.

- **Done when:** `a_retired_device_that_returns_reports_what_it_never_published` passes.
- **Approval:** approved
- **Detail:** [Device retirement](spec/device-retirement.md#a-returning-retired-device)

#### REQ-RET-09: Anchored history comes back

A returning device MUST re-emit, as one reconciliation batch under its new ID, the unpublished `identity.mint` and `alias.add` events that an authored `^anchor` in its synced Markdown refers to, aliasing to the existing ID when the block was indexed elsewhere.

- **Done when:** `retired_device_reemits_anchored_identity_and_alias_history_to_local_report`, `retired_device_aliases_reemitted_identity_to_an_existing_identity`, `retired_device_reconciles_anchored_history_after_a_note_rename` pass.
- **Approval:** approved
- **Detail:** [Device retirement](spec/device-retirement.md#a-returning-retired-device)

#### REQ-RET-10: A restored backup is a new device

Restoring a device from a backup MUST start a new device. Retiring the old one MUST need a yes, as in REQ-RET-01.

- **Done when:** `a_device_state_restored_from_a_backup_starts_a_new_device_and_asks_before_retiring` passes.
- **Approval:** approved
- **Detail:** [Device retirement](spec/device-retirement.md#a-returning-retired-device)

### PAT: Patching and moves

#### REQ-PAT-01: Offsets round-trip exactly

`SourceOffsetMap` MUST round-trip LF, CRLF, lone CR, mixed endings, emoji, and BOM, changing no byte it was not asked to change.

- **Done when:** `maps_mixed_line_endings_and_preserves_untouched_bytes`, `bom_round_trips_and_normalization_is_explicit`, `rejects_offsets_inside_utf8_characters_surrogates_and_crlf`, `an_edit_beside_a_lone_cr_never_joins_two_line_breaks_into_one`, `every_small_edit_keeps_the_editor_text_and_the_untouched_bytes` pass.
- **Approval:** approved
- **Basis:** INV-OFFSET-01
- **Detail:** [Patching and moves](spec/patching-and-moves.md#offsets)

#### REQ-PAT-02: Invalid UTF-8 is read-only

A file that is not valid UTF-8 MUST open read-only, and a patch to it MUST leave its bytes unchanged.

- **Done when:** `invalid_utf8_note_is_read_only_to_the_patch_command`, `link_slot_patch_refuses_a_non_utf8_note_without_changing_its_bytes` pass.
- **Approval:** approved
- **Detail:** [Patching and moves](spec/patching-and-moves.md#offsets)

#### REQ-PAT-03: Patches change only their target

`property.value`, `property.add`, `property.remove`, and `task.toggle` MUST change only the bytes they target, keeping BOM, line endings, and formatting.

- **Done when:** `patch_preserves_bom_crlf_and_unicode_bytes`, `frontmatter_span_patching_preserves_the_d46_lossless_yaml_corpus`, `task_toggle_uses_the_declared_complete_character` pass.
- **Approval:** approved
- **Detail:** [Patching and moves](spec/patching-and-moves.md#the-patcher)

#### REQ-PAT-04: An unchanged value writes nothing

A patch or save that changes nothing MUST leave the file byte-identical and untouched.

- **Done when:** `saving_unchanged_text_does_not_touch_the_file` passes.
- **Approval:** approved

#### REQ-PAT-05: A stale revision writes nothing

A patch made against a revision that is no longer current MUST be refused with no write.

- **Done when:** `stale_revision_conflicts_exit_two_for_remove_and_task_toggle`, `racing_patch_commands_with_one_revision_produce_one_save_and_one_conflict` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01

#### REQ-PAT-06: An anchor stays last

A property added to a block that ends in `^id` MUST go before the anchor, which stays the block's last token. Writing an anchor MUST give the block that anchor, or be refused with no write.

- **Done when:** `an_added_property_goes_before_the_blocks_anchor`, `an_anchor_that_would_not_take_is_refused_not_written` pass.
- **Approval:** approved
- **Detail:** [Patching and moves](spec/patching-and-moves.md#the-patcher)

#### REQ-PAT-07: Portable anchors are deterministic

`Make portable` MUST generate a deterministic 8-character base32 anchor.

- **Done when:** `portable_anchor_format_and_collision_derivation_are_stable`, `move_makes_generated_block_portable_with_deterministic_anchor` pass.
- **Approval:** approved

#### REQ-PAT-08: An interrupted block move never loses text

A block move MUST be journaled, and after an interruption MUST offer Finish and Dismiss, neither of which deletes text.

- **Done when:** `dismiss_before_the_commit_point_drops_only_the_journal`, `extract_recovery_rolls_forward_after_the_create_only_commit_point`, `dismiss_after_the_commit_point_keeps_both_copies_and_moves_the_identity`, `recovery_never_removes_a_block_edited_after_the_commit` pass.
- **Approval:** approved
- **Detail:** [Patching and moves](spec/patching-and-moves.md#block-moves)

#### REQ-PAT-09: Extracting keeps identity and links

`block.extract_to_note` MUST create the note through a constructor, keep the `block_id`s of the whole extracted subtree, repair anchor and heading links, and replace the source with `![[New Title]]`.

- **Done when:** `extract_heading_to_new_note_shifts_headings_heals_links_and_keeps_block_ids`, `an_extraction_into_a_template_that_has_the_anchor_is_refused`, `extracting_a_heading_makes_a_note_beside_the_source_and_leaves_an_embed` pass.
- **Approval:** approved
- **Detail:** [Patching and moves](spec/patching-and-moves.md#block-moves)

#### REQ-PAT-10: Templates run no code

Constructor templates (`{{slug}}`, `{{title}}`, `{{property}}`) MUST substitute text literally and execute no code.

- **Done when:** `parses_declared_templates_without_expanding_them`, `keeps_unicode_constructor_templates_literal` pass.
- **Approval:** approved
- **Detail:** [Patching and moves](spec/patching-and-moves.md#constructors)

#### REQ-PAT-11: Comrak dialect edge cases are covered

Tests MUST cover table `sourcepos`, same-line `$$...$$` followed by wikilinks, and frontmatter wikilink lists.

- **Done when:** `a_link_in_a_padded_table_cell_keeps_its_own_byte_range`, `a_wikilink_after_same_line_display_math_is_still_a_link`, `every_wikilink_in_a_front_matter_list_is_a_link` pass.
- **Approval:** approved
- **Detail:** [Patching and moves](spec/patching-and-moves.md#the-patcher)

#### REQ-PAT-12: A third-party YAML writer must earn its place

Before the app adopts a third-party YAML writer, that writer MUST keep every byte outside the edited key across the messy YAML corpus.

- **Done when:** The spike in `docs/spec/patching-and-moves.md` is run and records a result for each candidate.
- **Approval:** gated by the YAML writer spike
- **Detail:** [Patching and moves](spec/patching-and-moves.md#the-patcher)

#### REQ-PAT-13: A block move cuts whole lines

A block move or extraction MUST take whole source lines and remove the surrounding indentation and quote markers from the moved text. If it would change the kind or nesting of a block left behind, it MUST be refused with every note byte-identical, and recovery MUST apply the same check before removing source text.

- **Done when:** `moving_a_tab_nested_item_keeps_its_sibling`, `extracting_a_nested_item_keeps_the_list_around_it`, `a_move_that_would_change_a_remaining_block_is_refused`, `recovery_leaves_a_block_whose_removal_would_now_change_others` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Patching and moves](spec/patching-and-moves.md#block-moves)

#### REQ-PAT-14: A moved block arrives as it was

Before writing anything, a block move or extraction MUST check the planned destination. If a moved block, a block already there, or a block element inside one would change kind or nesting, it MUST be refused with every note byte-identical.

- **Done when:** `moving_a_nested_item_with_children_completes`, `a_destination_ending_in_an_unclosed_fence_or_comment_is_refused`, `a_change_inside_a_list_item_is_refused` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Patching and moves](spec/patching-and-moves.md#block-moves)

#### REQ-PAT-15: Front matter stays valid

A property patch MUST leave front matter that parsed before still parsing, with every other key unchanged. Otherwise it MUST be refused with no write.

- **Done when:** `removing_the_last_item_of_an_unindented_list_keeps_the_front_matter_valid`, `a_front_matter_patch_that_breaks_the_yaml_or_changes_another_property_is_refused`, `a_fence_inside_a_text_value_does_not_end_the_front_matter` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Patching and moves](spec/patching-and-moves.md#the-patcher)

#### REQ-PAT-16: An empty front matter block is empty

When the first two lines of a note are both `---`, they MUST be read as empty front matter and everything after them as body.

- **Done when:** `an_empty_front_matter_block_does_not_swallow_the_body`, `removing_the_only_property_leaves_the_body_readable`, `a_property_line_after_an_empty_front_matter_block_belongs_to_its_block`, `text_the_parser_shows_as_body_holds_no_front_matter_properties` pass.
- **Approval:** approved
- **Detail:** [Patching and moves](spec/patching-and-moves.md#parser-notes)

#### REQ-PAT-17: A written value reads back

After a property patch the key MUST read back as the requested value, with other properties and the surrounding body unchanged. Otherwise the patch MUST be refused with a diagnostic naming the key, changing no bytes. Spaces around an inline value are not part of it.

- **Done when:** `an_inline_value_that_would_not_read_back_is_refused`, `an_inline_value_that_reaches_past_its_own_text_is_refused`, `inline_values_that_read_back_are_written`, `a_refused_property_edit_leaves_the_file_and_the_draft_unchanged`, `spaces_around_an_inline_value_are_trimmed_not_refused` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Patching and moves](spec/patching-and-moves.md#the-patcher)

#### REQ-PAT-18: A list edit keeps its comment

Setting a list item MUST leave a comment on its line as a comment.

- **Done when:** `setting_an_empty_list_item_keeps_its_comment_apart` pass.
- **Approval:** approved
- **Detail:** [Patching and moves](spec/patching-and-moves.md#the-patcher)

#### REQ-PAT-19: New names can be linked

Creating or renaming MUST refuse a new name holding `#`, `^`, `[` or `]` before anything is written. Names that already exist keep working and can be renamed. Rewritten Markdown links MUST encode `#` and `%`.

- **Done when:** `a_new_name_that_links_cannot_spell_is_refused_and_writes_nothing`, `existing_names_that_links_cannot_spell_can_still_be_moved_and_renamed`, `markdown_links_encode_hash_and_percent`, `a_markdown_link_naming_a_file_with_a_hash_follows_that_file`, `a_wikilink_is_never_rewritten_into_a_folder_it_cannot_spell` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Patching and moves](spec/patching-and-moves.md#renames)

#### REQ-PAT-20: A rename sees every save

A rename MUST plan from an index that holds every save made before it. If saves keep arriving, it MUST be refused with no write.

- **Done when:** `a_rename_right_after_a_save_rewrites_the_saved_link`, `a_rename_rewrites_a_link_saved_while_it_waited_for_the_index` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Patching and moves](spec/patching-and-moves.md#renames)

#### REQ-PAT-21: A rewritten link changes only its name

A rename or block move that updates a link MUST change only the note name or block ID the link spells, leaving its label, escapes, title and quoting as written. A `[[link]]` that is the whole of a quoted front matter value is such a link: it MUST be rewritten too, and MUST be listed among the links to its target.

- **Done when:** `a_rename_keeps_the_escaped_pipe_of_a_table_link`, `a_rename_rewrites_a_link_wrapped_around_another_link`, `a_rename_replaces_the_whole_destination_of_a_markdown_link`, `a_rename_rewrites_links_written_in_front_matter`, `a_front_matter_link_stays_valid_yaml_when_the_new_name_needs_escaping`, `a_link_written_as_a_property_shows_on_both_notes`, `move_rewrites_block_links_in_tables_and_around_parentheses` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Patching and moves](spec/patching-and-moves.md#renames)

#### REQ-PAT-22: A rename leaves other links on their notes

A rename or move that gives an entry a name another one already has MUST rewrite each link that would then mean the arriving entry, so that it keeps meaning the one it meant before.

- **Done when:** `a_rename_to_a_used_name_keeps_other_links_on_their_note`, `a_move_nearer_the_top_keeps_links_on_the_note_they_meant`, `a_move_that_takes_no_link_over_rewrites_nothing_else` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Patching and moves](spec/patching-and-moves.md#renames)

### PRP: Properties and schemas

#### REQ-PRP-01: Add any property from the inspector

A person MUST be able to add a property of any name from the inspector and MUST choose its type; the app MUST NOT guess it. A name the note already uses in any letter case, or one holding `:`, `[`, `]`, or a line break, MUST be refused.

- **Done when:** `AddPropertyForm.test.tsx` and the "adding any property" tests in `PropertyInspector.test.tsx` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#adding-a-property)

#### REQ-PRP-02: Make a type from a note

A person MUST be able to make a type from a note without editing JSON. Making one MUST NOT replace a file or reuse an existing type's ID, and the ID MUST match `^[a-z0-9][a-z0-9-]{0,63}$`. A read-only vault MUST NOT offer it. Before saving, the dialog MUST say how many notes the chosen rule matches now, by the same matching as a saved type, and it MUST start from a rule that matches this note alone when there is one. The dialog MUST write only into the folder it was opened in, and opening a folder MUST close it.

- **Done when:** `a_defined_type_matches_the_note_it_came_from`, `a_type_rule_counts_the_notes_that_the_type_then_takes`, `defining_a_type_never_replaces_a_file`, `type_ids_are_safe_file_names`, `DefineTypeDialog.test.tsx`, and the definition dialog tests in `vault.test.ts` and `generation.test.ts` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#making-a-type)

#### REQ-PRP-03: Properties come from the note and the catalog

The indexer MUST read properties from frontmatter, `key:: value` lines, inline `[key:: value]` spans, and app values in the catalog, record the exact byte span of each one written in a note, and MUST NOT create properties from code.

- **Done when:** `extracts_typed_values_and_flags_duplicate_scope_keys`, `inline_span_brackets_are_balanced`, `code_creates_no_properties` pass.
- **Approval:** approved
- **Basis:** INV-PORT-01
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#where-properties-come-from)

#### REQ-PRP-04: A property belongs to one block

A `key:: value` paragraph after a heading, with at most one blank line between them, MUST attach to that heading, and an inline span MUST belong to the block that holds it.

- **Done when:** `heading_property_paragraph_attachment_obeys_blank_and_block_boundaries` passes.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#which-block-owns-a-property)

#### REQ-PRP-05: Duplicate keys conflict

Two values for one key in one scope MUST be a conflict with no effective value, and MUST block inherited values.

- **Done when:** `extracts_typed_values_and_flags_duplicate_scope_keys`, `a_store_conflict_belongs_to_the_scope_that_holds_it` pass.
- **Approval:** approved
- **Basis:** INV-CONFLICT-01
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#conflicts)

#### REQ-PRP-06: Only unset clears an inherited value

`!unset` in YAML, or `unset: true` in the catalog, MUST stop inheritance for a key. An empty or null value MUST NOT, and removing an app value MUST let inheritance resume.

- **Done when:** `seed_defaults_are_lowest_precedence_and_empty_or_null_are_not_unset`, `catalog_unset_stops_inheritance_and_remove_resumes_it_in_views_and_cache`, `a_cleared_app_value_reads_as_no_value_on_a_note_and_in_its_blocks` pass.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#inheritance)

#### REQ-PRP-07: A wrong-typed value is reported, not skipped

When a property uses `union`, `intersect`, `min`, or `max`, and any contributing scope holds a value of the wrong type, the result MUST have status `invalid_type` and no value.

- **Done when:** `gate_oracle_fuzz` and `one_wrong_typed_scope_is_an_invalid_type_in_every_combining_mode` pass.
- **Approval:** approved
- **Basis:** INV-CONFLICT-01
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#conflicts)

#### REQ-PRP-08: Values merge as the schema declares

A property MUST merge across scopes by its `x-notes.merge` mode: `override` (the default), `union`, `intersect`, `min`, or `max`. `!unset` MUST end the walk.

- **Done when:** `merge_strategies_and_unset_resolve_structural_scopes_without_mutation`, `effective_merge_views_cache_and_resolver_match_d103`, `a_field_without_a_type_reads_the_same_on_a_note_and_in_its_blocks` pass.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#inheritance)

#### REQ-PRP-09: A conflicted scope adds nothing to a merge

In a combining mode, a conflicted scope MUST contribute nothing to the result.

- **Done when:** `combining_modes_skip_a_conflicted_scope`, `conflicted_or_misstored_unset_does_not_stop_a_combining_merge` pass.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#conflicts)

#### REQ-PRP-10: Merging never blurs types

Merging MUST keep `1`, `1.0`, `true`, `"1"`, `null`, and objects distinct, compare dates in UTC, and treat `min` or `max` over mixed numbers and dates as a type conflict.

- **Done when:** `union_and_intersect_keep_json_types_distinct`, `min_max_mixing_numbers_and_dates_is_a_type_conflict`, `datetime_min_merge_uses_epoch_millisecond_tie_order_across_oracles` pass.
- **Approval:** approved
- **Basis:** INV-CONFLICT-01
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#conflicts)

#### REQ-PRP-11: Large integers stay exact

Integers beyond 2^53 MUST be stored, merged, and sent to the UI exactly.

- **Done when:** `integers_beyond_two_to_the_53_are_stored_and_read_exactly`, `effective_property_json_sends_big_integers_as_strings`, `integers_above_two_to_the_53_stay_exact_in_max` pass.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#value-types)

#### REQ-PRP-12: Matching schemas have a fixed order

When several schemas match, they MUST be ordered property selectors first, then tag selectors, then folder globs (most literal segments, then fewest wildcards), with ties broken by schema ID.

- **Done when:** `schema_match_precedence_and_validation_are_stable`, `schema_selector_ties_are_broken_by_id_within_each_class` pass.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#which-schemas-match)

#### REQ-PRP-13: Selectors compose and are never SQL

`x-notes.match` MUST support composable property, tag, folder, and `all` selectors, compiled to typed filters and never to SQL.

- **Done when:** `property_match_selectors_support_operators_composition_and_no_default_match`, `match_selectors_support_all_normalized_text_nested_tags_and_specificity` pass.
- **Approval:** approved
- **Basis:** INV-CORE-01
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#which-schemas-match)

#### REQ-PRP-14: Schemas use a closed subset

Schemas MUST use the closed JSON Schema 2020-12 subset. An unsupported keyword MUST be accepted, ignored, and reported once as information.

- **Done when:** `unsupported_schema_keywords_are_reported_once_as_info_on_the_schema_file`, `pattern_and_format_report_values_that_do_not_match` pass.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#schema-keywords)

#### REQ-PRP-15: Validation never blocks a save

A validation diagnostic MUST NOT block a save.

- **Done when:** `schema_validation_diagnostics_do_not_block_revision_checked_saves` passes.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#schema-keywords)

#### REQ-PRP-16: Schemas can target notes or blocks

A schema MUST be able to declare `applies_to` as `note`, `block`, or `both`, and the matching note and block schemas MUST compose at each scope.

- **Done when:** `a_note_schema_matches_notes_only_and_a_block_schema_blocks_only` matches one schema on a note only and one on a block only.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#which-schemas-match)

#### REQ-PRP-17: Task statuses are declared

Task statuses MUST come from `.notes-app/tasks.json`. Without the file, `x` and `X` MUST count as complete and every other character as open.

- **Done when:** `declared_task_statuses_drive_rollups_diagnostics_and_reload`, `open_tasks_are_not_undeclared_with_or_without_a_status_file` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#task-statuses)

#### REQ-PRP-18: Unknown task statuses are reported

With `tasks.json` present, an undeclared status character MUST count as open and be reported as information.

- **Done when:** `declared_task_statuses_drive_rollups_diagnostics_and_reload` passes.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#task-statuses)

#### REQ-PRP-19: An effective value names its axis

An effective-property response MUST say which inheritance axis produced it.

- **Done when:** `effective_properties_report_the_structural_axis_and_defer_declared_axes` passes.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#inheritance)

#### REQ-PRP-20: Written values beat computed ones

A value written by the person or the app, direct or inherited, MUST beat a computed value, which MUST beat a seed default. The overridden computed value MUST be marked.

- **Done when:** `derived_values_follow_authored_inherited_default_clear_and_conflict_precedence`, `authored_and_app_values_override_formulas_on_current_and_linked_notes` pass.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#computed-properties)

#### REQ-PRP-21: Computed values are never written

A computed value MUST be a read-only virtual property that names its source, and MUST NOT be written to Markdown.

- **Done when:** `derivation_rules_are_read_only_ordered_and_conflicting_rules_are_disabled_per_key` passes.
- **Approval:** approved
- **Basis:** INV-PORT-01
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#computed-properties)

#### REQ-PRP-22: Disagreeing computed values conflict

A computed null MUST yield nothing, and a schema formula and a rule that give different values MUST conflict.

- **Done when:** `null_schema_formulas_leave_seed_defaults_on_current_and_linked_notes`, `disagreeing_schema_formulas_and_rules_conflict_on_current_and_linked_notes` pass.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#computed-properties)

#### REQ-PRP-23: A broken rule fails alone

A rule that does not compile MUST be reported once on its file, rules in a dependency cycle MUST be disabled without disabling others, and a rule that fails on one note MUST give null and a warning there.

- **Done when:** `rule_compile_errors_are_reported_once_on_the_rule_file_with_a_line`, `a_problem_names_its_own_rule_after_a_byte_order_mark_or_a_comment`, `disables_only_rules_in_a_dependency_cycle`, `derivation_failures_are_note_warnings_and_summarized_once_per_note` pass.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#computed-properties)

#### REQ-PRP-24: Schemas are seen and changed in the app

Settings MUST list every schema file with how many notes it describes, also one the app cannot read, and MUST let the person add, change and delete one. A save MUST keep the order of the properties and every member the form does not show, and MUST NOT replace a file that changed since it was read. A schema the app could not use MUST be refused. Neither a save nor a delete may change a note, and a deleted file MUST be kept.

- **Done when:** `a_schema_file_is_added_changed_and_listed_as_it_was_written`, `a_schema_the_app_could_not_use_is_refused_and_an_unusable_file_is_listed`, `deleting_a_schema_keeps_the_notes_and_the_file`, `SchemasPanel.test.tsx` pass.
- **Approval:** approved
- **Detail:** [Properties and schemas](spec/properties-and-schemas.md#the-schemas-section)

### ONT: Ontology and relations

#### REQ-ONT-01: Typed links work without setup

A property whose value is a `[[link]]` MUST be stored as a relation under its own name, declared or not.

- **Done when:** `undeclared_typed_links_are_relations_in_a_plain_vault` passes.
- **Approval:** approved
- **Detail:** [Undeclared relations](spec/ontology-and-relations.md#undeclared-relations)

#### REQ-ONT-02: Saving a relation definition loses nothing

Saving a relation definition MUST change only that relation's answers in `.notes-app/predicates.json`, keeping other entries, unknown keys and a byte order mark. A file that changed since it was read, or cannot be read, MUST be left as it is.

- **Done when:** `defining_a_relation_keeps_other_entries_and_unknown_keys`, `editing_a_relation_keeps_the_byte_order_mark`, `a_hand_edit_made_meanwhile_is_kept` and `an_unreadable_definition_file_is_left_alone` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#defining-a-relation)

#### REQ-ONT-03: Define a relation on screen

A person MUST be able to define a relation without editing JSON, from an inspector row whose value is a link or from the command "Define a relation". A read-only vault MUST NOT offer either. The dialog MUST write only into the folder it was opened in, and opening a folder MUST close it.

- **Done when:** `DefineRelationDialog.test.tsx`, the "defining a relation" tests in `PropertyInspector.test.tsx`, and the definition dialog tests in `vault.test.ts` and `generation.test.ts` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#defining-a-relation)

#### REQ-ONT-04: Declared predicates add virtual edges

A predicate's `inverse`, `symmetric`, and `transitive` options MUST add virtual edges, to at most `max_depth` (default 12), without changing Markdown.

- **Done when:** `declared_predicates_build_inverse_closure_and_non_blocking_diagnostics`, `reads_predicate_options_and_caps_transitive_depth` pass.
- **Approval:** approved
- **Basis:** INV-PORT-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#predicates)

#### REQ-ONT-05: A bad declaration is skipped, not fatal

An invalid predicate or inference rule declaration MUST be reported and skipped without stopping indexing.

- **Done when:** `invalid_predicate_documents_are_diagnostics_not_load_failures`, `bad_declarations_are_reported_and_never_stop_indexing`, `a_malformed_rule_is_reported_and_the_other_rules_still_apply` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#predicates)

#### REQ-ONT-06: Domain and range are checked, not enforced

A predicate's `domain` and `range` list schema IDs, an end MUST match at least one of them, and a miss MUST be a non-blocking diagnostic.

- **Done when:** `declared_predicates_build_inverse_closure_and_non_blocking_diagnostics`, `property_link_suggestions_use_the_range_and_field_ranking` pass.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#predicates)

#### REQ-ONT-07: Promoted links become typed edges

A predicate MAY declare `promote` scope selectors, and matching links MUST then become virtual typed edges without altering Markdown.

- **Done when:** `promoted_links_respect_heading_scopes_and_skip_embeds_and_code`, `a_promotion_scope_uses_a_default_only_where_nothing_is_written` pass.
- **Approval:** approved
- **Basis:** INV-PORT-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#promoted-links)

#### REQ-ONT-08: A schema declares its children

A schema's `x-notes.children` predicate MUST define its relational children, and an unresolved name MUST be a diagnostic.

- **Done when:** `relational_collections_and_nearest_use_declared_predicates_and_schema_binding`, `unavailable_formula_names_are_reported_once_and_evaluate_silently` pass.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#predicates)

#### REQ-ONT-09: Aliases do not resolve silently

A bare `[[Alias]]` MUST NOT resolve through a frontmatter alias. Completion MUST insert `[[Target|Alias]]`, and colliding aliases MUST be diagnosed.

- **Done when:** `ambiguous_bare_links_and_duplicate_aliases_are_diagnostics` passes, as does "uses a collision label while keeping alias insertion intact" in `completion.test.ts`.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#aliases-and-homonyms)

#### REQ-ONT-10: Disambiguation only ranks

`disambiguate_by`, declared on link-type fields, MUST change only completion ranking, labels, and suggestions, never what a link resolves to.

- **Done when:** `schema_disambiguation_ranks_only_completion_candidates`, `alias_suggestion_labels_use_each_candidates_ordered_link_keys`, `a_shared_alias_label_shows_a_number_as_the_note_writes_it` pass.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#aliases-and-homonyms)

#### REQ-ONT-11: Link metrics have one definition each

`backlink_count`, `in_degree_distinct`, and `in_edge_count` MUST exclude self-edges, and the last two MUST count only stored edges, never virtual or inferred ones.

- **Done when:** `link_metrics_exclude_self_edges_and_inferred_rows`, `in_degree_distinct_and_in_edge_count_exclude_self_edges_and_count_occurrences`, `inferred_edges_never_count_in_link_metrics`, `in_degree_is_not_a_formula_name` pass.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#link-metrics)

#### REQ-ONT-12: Declared inheritance axes are reserved

`inherit_from` MUST be ignored and reported once as information until it is built.

- **Done when:** `effective_properties_report_the_structural_axis_and_defer_declared_axes` passes.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#reserved-keys)

#### REQ-ONT-13: Nearest reads asserted file values

`nearest()` MUST walk a predicate's closure nearest first over asserted file-level values, ignoring block values and seed defaults, and MUST report a conflict when equally near values disagree.

- **Done when:** `relational_collections_and_nearest_use_declared_predicates_and_schema_binding`, `nearest_skips_conflicted_file_roots_and_ignores_block_values` pass.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#nearest)

#### REQ-ONT-14: Nearest never skips silently

When `nearest()` cannot read a note, it MUST report one diagnostic with the count and the first five paths.

- **Done when:** `nearest_reports_the_unreadable_notes_it_skipped` passes.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#nearest)

#### REQ-ONT-15: New notes from typed links fit the range

Opening an unresolved typed link MUST pass the predicate's range schemas to the constructor picker.

- **Done when:** `constructor_hints_use_unresolved_edge_spans_and_join_ranges_in_registry_order` passes.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#predicates)

#### REQ-ONT-16: Links resolve when read

The index MUST store a link as the note wrote it and resolve its target when read. The stored target columns are a derived copy for `note_link_metrics`, refreshed after every parse.

- **Done when:** `a_backlink_is_read_once_the_missing_note_appears_without_reading_the_source_again` passes.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#differences-from-the-schema-contract)

#### REQ-ONT-17: Concept files load whole or not at all

Concept schemes MUST be declared in `.notes-app/schemes/` and `.notes-app/concepts/`, and a file that is invalid or over its limits MUST be skipped whole with a diagnostic.

- **Done when:** `declared_schemes_and_concepts_become_entities_labels_and_redirects`, `an_invalid_concepts_file_is_reported_and_leaves_no_rows`, `limits_skip_the_file_with_a_diagnostic` pass.
- **Approval:** provisional
- **Basis:** INV-SAFE-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#concept-schemes)

#### REQ-ONT-18: Vocabulary packs are read-only and yield to the vault

A vocabulary pack MUST be read-only, and the vault's own scheme MUST win a clash, with a diagnostic.

- **Done when:** `a_vocabulary_pack_fills_the_same_tables_with_origin_pack_and_follows_its_files`, `the_vaults_own_scheme_wins_over_a_pack_and_the_clash_is_reported` pass.
- **Approval:** provisional
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#concept-schemes)

#### REQ-ONT-19: Redirects cannot loop

A concept redirect that would close a cycle MUST be refused.

- **Done when:** `redirect_updates_are_cycle_guarded_and_kind_is_checked`, `redirects_to_unknown_concepts_or_that_close_a_cycle_are_dropped_with_a_diagnostic` pass.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#concept-schemes)

#### REQ-ONT-20: Concepts complete by any label

`[[` completion MUST offer active concepts by any label with their scheme, and a field with a declared range MUST offer notes only.

- **Done when:** `homonym_concepts_from_two_schemes_are_both_offered_with_their_own_scheme_and_scope`, `an_alt_label_matches_and_shows_as_the_alias_of_the_preferred_label`, `deprecated_concepts_are_not_offered_and_a_concept_appears_once`, `a_link_field_with_a_declared_range_offers_notes_only` pass.
- **Approval:** provisional
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#concept-schemes)

#### REQ-ONT-21: Lines under a relation qualify it

A child bullet or inline span under a relation MUST become a qualifier of that relation, with its exact byte span.

- **Done when:** `child_bullets_under_a_relation_become_qualifiers_with_byte_spans`, `an_inline_span_in_the_relations_block_qualifies_it` pass.
- **Approval:** provisional
- **Basis:** INV-PORT-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#qualifiers)

#### REQ-ONT-22: Qualifiers never hang on a position

A qualifier MUST attach through an `assertion_key` built from an anchor or from content, never from an ordinal.

- **Done when:** `the_assertion_key_survives_text_inserted_above_and_a_reorder`, `duplicate_relations_get_distinct_keys_that_do_not_depend_on_position` pass.
- **Approval:** approved
- **Basis:** INV-ANCHOR-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#qualifiers)

#### REQ-ONT-23: Ambiguous relations suggest an anchor

Duplicate relations without an anchor SHOULD raise an informational suggestion to make the block portable.

- **Done when:** `duplicate_relations_without_an_anchor_suggest_make_portable_and_anchored_or_unique_ones_do_not` passes.
- **Approval:** provisional
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#qualifiers)

#### REQ-ONT-24: Link qualifiers name their entity

A link-valued qualifier MUST record the entity it names, or nothing when it names none.

- **Done when:** `a_link_valued_qualifier_resolves_to_the_note_it_names_and_is_null_when_it_does_not` passes.
- **Approval:** provisional
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#qualifiers)

#### REQ-ONT-25: Catalog qualifiers wait for the gate

Qualifiers stored in the catalog MUST NOT be offered until the [Dual-Authority Gate](#dual-authority-gate) passes, and the indexer MUST NOT write or remove them.

- **Done when:** The Dual-Authority Gate passes, and `catalog_qualifiers_are_never_written_or_removed_by_the_indexer` passes.
- **Approval:** gated by Dual-Authority Gate
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#qualifiers)

#### REQ-ONT-26: Inferred edges are derived and traceable

Inferred edges MUST come from stored edges only, carry a trace, never repeat a stored edge or point at their own source, and never be saved as authored.

- **Done when:** `inferred_rows_carry_a_trace_and_are_not_stored_edges`, `the_oracle_derives_symmetric_inverse_and_transitive_edges_without_duplicating_stored_ones` pass.
- **Approval:** provisional
- **Basis:** INV-CORE-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#inferred-edges)

#### REQ-ONT-27: Sub-properties infer edges

`sub_property_of` MUST add inferred edges, and a cycle among declarations MUST terminate. A chain MUST be declared only as a `[[derive_edge]]` rule; `property_chain` MUST be reported with a diagnostic that names `[[derive_edge]]`.

- **Done when:** `a_sub_property_hierarchy_cycle_terminates_and_never_infers_the_predicate_itself`, `property_chain_points_to_derive_edge` pass.
- **Approval:** provisional
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#inferred-edges)

#### REQ-ONT-28: Derive-edge rules follow their chain

A `[[derive_edge]]` rule MUST add inferred edges along its chain, only for sources that pass its `when` guard.

- **Done when:** `chain_steps_read_a_caret_as_backward`, `derive_edge_rules_load_in_file_order_and_a_bad_rule_skips_only_itself`, `a_when_guard_lets_a_derive_edge_fire_only_for_sources_it_accepts`, `a_when_guard_must_compile_and_read_only_the_source_notes_properties`, `a_when_guard_reads_number_properties` pass.
- **Approval:** provisional
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#inferred-edges)

#### REQ-ONT-29: An oversized inference yields nothing

An inference pass over 500,000 rows MUST produce no inferred edges and one diagnostic.

- **Done when:** `a_breach_of_the_row_limit_yields_nothing_not_a_partial_result` passes.
- **Approval:** provisional
- **Basis:** INV-SAFE-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#inferred-edges)

#### REQ-ONT-30: Relation shape violations only warn

`asymmetric`, `irreflexive`, `disjoint_with`, and `cycle_policy` violations MUST be non-blocking diagnostics, and `cycle_policy` MUST default to `warn`.

- **Done when:** `an_irreflexive_predicate_flags_a_note_that_relates_to_itself`, `an_asymmetric_predicate_flags_both_directions_of_a_pair`, `a_cycle_warns_by_default_errors_on_request_and_is_silent_when_ignored`, `disjoint_predicates_flag_the_same_pair_in_the_same_direction_once_per_edge` pass.
- **Approval:** provisional
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#relation-shapes)

#### REQ-ONT-31: Catalog qualifiers stand apart from edges

A `catalog` or `pack` qualifier MUST NOT point at an edge row, so that it survives when edges are rebuilt.

- **Done when:** `qualifier_origin_decides_whether_an_edge_id_is_allowed`, `catalog_qualifiers_survive_an_edge_rebuild_and_markdown_ones_do_not` pass.
- **Approval:** approved
- **Basis:** INV-ANCHOR-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#qualifiers)

#### REQ-ONT-32: Link completion can make a new concept

Where `[[` completion in the note editor offers concepts, it MUST also offer "New concept" for any typed name, listed after every match. Choosing it MUST ask for the name, a scheme (one the vault declares, or a new one given by its title), the ID and an optional scope note. It MUST write nothing until the person confirms, and then MUST insert the link completion writes for an existing concept.

- **Done when:** `a_concept_is_added_to_a_declared_scheme_and_completes_as_a_link`, `a_concept_is_added_with_a_new_scheme_named_by_its_title`, `a_field_that_takes_only_notes_takes_no_concept` pass, and `NewConceptDialog.test.tsx` and `completion.test.ts` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#new-concepts)

#### REQ-ONT-33: A new ID comes from the name, once

The app MUST suggest the ID of a new concept or scheme from its name, and the person MAY change it before saving. The app MUST NOT change an ID afterwards. When the scheme already has the concept's ID or name, the app MUST show that concept and let the person use it or make a separate one, with the next free number added to the ID if it is taken.

- **Done when:** `a_suggested_id_is_the_name_in_lower_case_with_hyphens`, `a_second_meaning_of_one_name_is_shown_and_takes_the_next_number` pass.
- **Approval:** approved
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#new-concepts)

#### REQ-ONT-34: Adding a concept disturbs nothing

Adding a concept MUST append one line to the scheme's concepts file and leave every existing byte as it was, and a new scheme MUST NOT replace a file. The app MUST refuse, writing nothing, when the concepts file is invalid, read-only, changed since it was read, or would pass a limit. It MUST NOT write a vocabulary pack.

- **Done when:** `adding_a_concept_keeps_every_existing_byte`, `a_concept_is_refused_when_the_file_cannot_take_it_and_nothing_is_written`, `a_new_scheme_does_not_take_the_id_of_a_vocabulary_pack_scheme` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#new-concepts)

#### REQ-ONT-35: A typed link states one relation

`[[name:: target]]` MUST link to `target` and state the relation `name` from its note to it, in the body and in front matter, once for each written link. A rename MUST keep `name`. A `scheme:id` link, a `::` inside a heading or a name holding a dot, and an empty target MUST state nothing.

- **Done when:** `a_typed_link_states_its_relation_wherever_it_is_written`, `one_written_link_states_one_relation`, `a_typed_link_is_a_property_of_its_note_and_follows_edits`, `a_rename_of_a_typed_link_keeps_its_relation`, `comrak_meets_the_shared_syntax_spec` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#typed-links)

#### REQ-ONT-36: Relation declarations build on each other

A relation MAY name others it `extends` and declare the `qualifiers` said under its statements. A missing or wrong qualifier MUST only warn, and a relation that extends itself or an undeclared name MUST be reported.

- **Done when:** `a_typed_link_takes_qualifiers_and_declared_rules`, `what_is_said_under_a_relation_is_checked_and_never_refused` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#declarations-that-build-on-each-other)

#### REQ-ONT-37: The mapping is declared and never guessed

Terms, subject and graph templates, datatypes and prefixes MUST come only from declared files. An invalid `.notes-app/mapping.json`, unknown keys included, MUST be skipped whole and reported. A term that is neither a full IRI nor under a declared prefix MUST be reported and not written. A template with a missing value MUST NOT be half filled.

- **Done when:** `a_mapping_file_is_used_whole_or_not_at_all`, `what_cannot_be_mapped_is_reported_and_never_guessed`, `an_undeclared_prefix_is_reported_and_never_written`, `a_misspelled_mapping_key_skips_the_file` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#mapping-to-rdf)

#### REQ-ONT-38: A note ID carries the relations the note states

A note's full ID MUST be its stored ID, then, when the note states a relation, `~` and a digest of the predicate, object and graph of each. Every earlier full ID MUST still find the note. A note's default URI MUST use the stored ID, so that it does not change with the relations, and the `trig-1.1` export MUST record the full ID beside it. Nothing is written into the note or the catalog.

- **Done when:** `a_note_id_carries_its_relations_and_still_finds_the_note`, `a_note_name_carries_relations_and_any_copy_of_it_finds_the_note`, `trig_and_note_id_carry_the_relations_and_an_old_id_still_finds_its_note`, `an_exported_address_stays_when_relations_change`, `a_note_id_does_not_change_with_the_base_or_the_mapping_file` pass.
- **Approval:** provisional
- **Basis:** REQ-IDN-05
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#note-ids-and-uris)

#### REQ-ONT-39: A statement has a subject, predicate, object, graph and term

The `trig-1.1` export MUST write each relation that resolves as a triple in its graph, name each written one with a statement ID that carries its qualifiers, and report what it leaves out. An inferred relation MUST NOT be named as a written statement.

- **Done when:** `statements_carry_subject_predicate_object_graph_and_term`, `trig_and_note_id_carry_the_relations_and_an_old_id_still_finds_its_note` pass.
- **Approval:** provisional
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#rdf-export)

#### REQ-ONT-40: A relation declaration says what its statements should be

A relation MAY be labelled, described, deprecated with a successor, or abstract; limit targets per note and notes per target; require a fewest number for its domain; and limit a qualifier's values, range and repetition, or close the list of qualifiers. Every breach MUST only warn.

- **Done when:** `a_deprecated_or_abstract_relation_warns_where_it_is_written`, `max_and_target_max_count_each_end`, `min_reaches_a_note_in_the_domain_that_names_nothing`, `qualifier_values_bounds_and_a_closed_list_are_checked` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#what-a-declaration-can-limit)

#### REQ-ONT-41: Relations can be declared, changed and deleted in a panel

The app MUST list every declared or written relation and let the person declare, change and delete declarations. A change MUST keep what the form does not show and be refused when the file changed. Deleting MUST say what it touches first, remove the mentions in other relations, and leave notes and other files unchanged.

- **Done when:** `the_relations_list_has_declared_and_written_relations_with_their_uses`, `saving_a_relation_schema_keeps_the_rest_and_refuses_a_new_problem`, `deleting_a_relation_forgets_it_elsewhere_and_leaves_notes_alone`, `RelationsPanel.test.tsx` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#the-relations-panel)

#### REQ-ONT-42: A relation can be renamed everywhere it is written

The app MUST show every note line and file a rename would change, and what it would leave, before writing. It MUST apply only that preview as a migration that rewrites property keys, typed links and the declarations that name the relation, and MUST refuse a name that would merge two declared relations.

- **Done when:** `renaming_a_relation_previews_then_rewrites_every_place_it_is_written`, `a_rename_skips_what_it_would_merge_and_refuses_a_stale_preview`, `RelationsPanel.test.tsx` pass.
- **Approval:** provisional
- **Basis:** INV-SAFE-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#renaming-a-relation)

#### REQ-ONT-43: A concept says how it corresponds to terms elsewhere

The app MUST read correspondences from SSSOM files in `.notes-app/mappings/` without rewriting them, skipping an invalid or over-limit file whole with a diagnostic. It MUST show a concept's rows when a `scheme:id` link to it is followed, export them in `trig-1.1` with their justification, never export a row marked `Not` as holding, and report a row that names a missing or retired concept.

- **Done when:** `a_mapping_file_is_read_as_sssom_writes_it`, `an_invalid_mapping_file_is_reported_and_gives_no_rows`, `a_row_naming_a_missing_or_retired_concept_is_reported`, `a_mapping_file_is_exported_with_why_each_row_is_there`, `a_concept_card_shows_its_labels_replacement_and_mappings_both_ways`, `ConceptCardDialog.test.tsx` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#concept-mappings)

#### REQ-ONT-44: What export has no term for can be listed

On request the app MUST list the note types, file-level properties and relations that have no usable RDF term, and the messages the `trig-1.1` export reports. It MUST write nothing and add no diagnostic.

- **Done when:** `coverage_lists_what_has_no_term_and_what_export_leaves_out`, `coverage_reports_a_bad_term_once_and_a_skipped_mapping_file`, `coverage_of_an_empty_vault_is_all_zero`, `mapping_coverage_prints_gaps_and_writes_nothing`, `CoverageDialog.test.tsx` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Ontology and relations](spec/ontology-and-relations.md#mapping-coverage)

### VUE: Queries and views

#### REQ-VUE-01: Expressions are bounded

Formulas and filters MUST stay within 4,096 bytes, 128 syntax nodes, depth 16, 4 nested filters, and 10,000 scan rows per cell, and a breach MUST give a diagnostic, never a partial result.

- **Done when:** `the_expression_limits_match_the_contract`, `a_row_over_the_scan_limit_names_the_row_and_formula`, `reports_cycles_null_errors_and_collection_limits_without_partial_counts` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Queries and views](spec/queries-and-views.md#expressions)

#### REQ-VUE-02: Queries are typed, never SQL

The UI and CLI MUST send typed specs and IDs, never SQL or formula text to execute.

- **Done when:** `query_run_rejects_sql_and_runs_a_typed_view_spec`, `saved_views_filter_sort_group_and_page_without_sending_query_text_from_host`, `expressions_compile_with_stage_3_grammar_and_never_sql`, `a_board_keeps_equal_numbers_in_one_column_wherever_they_come_from` pass.
- **Approval:** approved
- **Basis:** INV-CORE-01
- **Detail:** [Queries and views](spec/queries-and-views.md#expressions)

#### REQ-VUE-03: The expression language has built-ins

Expressions MUST provide `today()`, `days_between()`, `nearest()`, `diagnostic_count`, `task_progress`, `backlink_count`, `in_degree_distinct`, and `in_edge_count`.

- **Done when:** `date_functions_use_iso_dates`, `today_rules_change_with_the_date_and_report_their_use`, `declared_task_statuses_drive_rollups_diagnostics_and_reload`, `typed_queries_filter_pages_and_evaluate_schema_formulas_and_relations`, `in_degree_distinct_and_in_edge_count_exclude_self_edges_and_count_occurrences` pass.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#expressions)

#### REQ-VUE-04: Diagnostic counts cannot feed themselves

`diagnostic_count` MUST leave out formula and guard diagnostics, and MUST leave out shape diagnostics inside a `requires_if` condition.

- **Done when:** `diagnostic_count_excludes_formula_diagnostics`, `shape_conditions_exclude_shape_diagnostics_but_formula_counts_include_them` pass.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#expressions)

#### REQ-VUE-05: Five saved view kinds

Saved views MUST support `table`, `list`, `board`, `tree`, and `graph`, and a malformed view file MUST be a diagnostic that leaves the others working.

- **Done when:** `loads_valid_views_and_keeps_malformed_specs_as_diagnostics` passes.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Queries and views](spec/queries-and-views.md#saved-views)

#### REQ-VUE-06: Lists and tables work without a file

List and table views MUST work in memory over a folder, tag, schema, expression, or focus, without saving a view.

- **Done when:** `an_inline_spec_needs_only_kind_and_source_and_takes_in_memory_defaults`, `in_memory_panel_defaults_keep_intrinsic_fields_typed_and_refresh_modified_stat` pass.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#views-without-a-file)

#### REQ-VUE-07: File fields are intrinsic

`name`, `path`, and `modified` MUST be read-only file fields that cannot collide with properties, with `modified` in UTC milliseconds.

- **Done when:** `in_memory_panel_defaults_keep_intrinsic_fields_typed_and_refresh_modified_stat` passes.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Queries and views](spec/queries-and-views.md#views-without-a-file)

#### REQ-VUE-08: Trees have stated defaults

A tree view MUST take its predicate from the view or its source, follow incoming edges by default, and stop at the predicate's `max_depth`, or 12.

- **Done when:** `saved_tree_defaults_use_predicate_depth_and_fall_back_to_twelve`, `tree_panel_depth_defaults_to_the_predicate_limit`, `a_tree_panel_that_follows_focus_needs_no_source` pass.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#trees)

#### REQ-VUE-09: A tree shows each note once

A tree panel MUST root at its reference note, and a note with several parents MUST appear once, at its shallowest depth, noting the others.

- **Done when:** `saved_tree_view_expands_a_focused_note_through_declared_inverse_edges` passes, as do the multiple-parent cases in `QueryTree.test.tsx`.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#trees)

#### REQ-VUE-10: Panel adjustments stay local until saved

Column and sort changes MUST persist per panel in `workspace-state.json` and change the view only through "Save as view". Rows equal under the sort MUST be ordered by name, then path.

- **Done when:** `column_overrides_apply_to_a_saved_view_and_keep_its_own_fields_as_defaults` and `saved_view_rows_with_equal_values_are_ordered_by_name_then_path` pass, as do the column and sort cases in `app/src/features/views`.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#saved-views)

#### REQ-VUE-11: View blocks run without editing the note

A fenced `view` block MUST hold a saved view ID or inline JSON, treat the containing note as its focus, and never change the Markdown to run.

- **Done when:** `fenced_view_blocks_run_from_live_and_static_editor_sessions`, `a_saved_view_id_stands_alone_on_one_line`, `live_view_block_requests_carry_the_core_note_revision_and_ordinal` pass.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#view-blocks)

#### REQ-VUE-12: Static view blocks are capped

A static or hover rendering of a view block MUST be read-only and show at most 20 rows.

- **Done when:** The test "draws a static block read-only, capped at its row limit, and counts the rest" passes.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#view-blocks)

#### REQ-VUE-13: View writes use the patch path

A board drop or graph connection MUST write through the same revision-checked patch path as the inspector.

- **Done when:** `saved_view_drop_and_connect_use_revision_checked_property_patches`, `racing_saved_view_connections_do_not_overwrite_each_other` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Queries and views](spec/queries-and-views.md#write-backs)

#### REQ-VUE-14: Connecting outside domain or range asks first

When a connection fails a declared domain or range, the app MUST name the failing side and write only after a yes.

- **Done when:** `saved_view_connect_writes_only_after_confirming_failed_domain_and_range`, `saved_view_connect_does_not_check_undeclared_domain_or_range` pass.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#write-backs)

#### REQ-VUE-15: Replacing a single value asks first

Overwriting a `cardinality: one` value by connect or CLI MUST take a second confirmation that names the value expected there.

- **Done when:** `cardinality_one_connect_requires_confirmation_and_rechecks_the_seen_value`, `patch_requires_replace_confirmation_and_stale_revisions_exit_two` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Queries and views](spec/queries-and-views.md#write-backs)

#### REQ-VUE-16: App writes refresh views at once

An app-value write MUST emit the query update for open views without waiting for a file change.

- **Done when:** `app_property_write_emits_index_update_for_saved_view_refresh` passes.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#saved-views)

#### REQ-VUE-17: A lens narrows any view

Views, view blocks, and `context.compile` MAY take a `lens` with `include_inferred`, `max_inference_hops`, and `qualifier_filter`, and an unbuilt key MUST be rejected.

- **Done when:** `a_lens_can_turn_inferred_edges_off`, `max_inference_hops_cuts_inferred_edges_deeper_than_it_but_not_stored_ones`, `a_qualifier_filter_keeps_stored_and_inferred_edges_that_carry_the_qualifier`, `a_lens_key_that_is_not_built_is_rejected_instead_of_ignored` pass.
- **Approval:** provisional
- **Detail:** [Queries and views](spec/queries-and-views.md#lenses)

#### REQ-VUE-18: Lenses may filter by scheme and date

A `lens` MAY later filter by `schemes` and `as_of`.

- **Done when:** Not defined yet.
- **Approval:** deferred
- **Detail:** [Queries and views](spec/queries-and-views.md#lenses)

#### REQ-VUE-19: Graphs mark inferred edges

Graph views MUST show inferred edges marked as such, without repeating a stored edge.

- **Done when:** `a_graph_view_adds_inferred_edges_and_never_repeats_a_stored_one`, `only_a_graph_view_gets_inferred_edges` pass.
- **Approval:** provisional
- **Detail:** [Queries and views](spec/queries-and-views.md#saved-views)

#### REQ-VUE-20: Query caches match their oracles

After any edit, the query caches and search index MUST match what their reference views or Rust oracles compute.

- **Done when:** `ancestry_and_effective_property_caches_match_views_after_full_and_incremental_sync`, `randomized_edits_match_full_reparse_for_index_caches`, `the_cache_matches_the_oracle_across_random_edits_deletes_and_dangling_links` pass.
- **Approval:** approved
- **Basis:** INV-IDX-01
- **Detail:** [Queries and views](spec/queries-and-views.md#caches)

#### REQ-VUE-21: A connection is written where the drag began

`on_connect` MUST write the link property at the scope the drag started from.

- **Done when:** `a_connection_from_a_block_is_written_under_that_heading` passes.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#write-backs)

#### REQ-VUE-22: Missing file times sort last

A row without a `modified` value MUST sort last, without a diagnostic.

- **Done when:** `a_row_without_a_modified_time_sorts_last_in_either_direction` passes.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#views-without-a-file)

#### REQ-VUE-23: A click opens an entry

A click on a list or tree row, on the name in a table row, or on a board card MUST open its note, as Enter does from the keyboard. A click on a tree row's arrow MUST fold or unfold the branch without opening it.

- **Done when:** The tests "opens an entry that is clicked", "opens an entry whose name is clicked, and only selects other cells", and "opens a clicked note, and folds a branch from its arrow without opening it" pass.
- **Approval:** approved
- **Detail:** [Queries and views](spec/queries-and-views.md#opening-entries)

#### REQ-VUE-24: Board cards move between columns

When a saved board view's `on_drop` sets the field its columns are grouped by, dragging a card to another column, or pressing Alt with Left or Right on it, MUST write that column's value to the note. A column with no value takes no card. A column emptied while the board is open MUST stay in its place. An inline view, a static view block, and a read-only vault move nothing. A card that could not be written MUST say why.

- **Done when:** `boardDrag.test.tsx`, the test "moves a card to another column when the view declares the drop", and the test "lets a card move only on a live, saved board whose view declares the drop" pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Queries and views](spec/queries-and-views.md#write-backs)

#### REQ-VUE-25: A list that cannot be read says so

A saved view panel, a board panel, the links list, the outline, or the tag list that cannot be read MUST say why and offer to read again. It MUST NOT show as empty.

- **Done when:** The tests "says so and reads again, instead of claiming no note links here", "shows why the headings could not be read, and reads them again", "reads the board again after it could not be read", and "reads a view again after it could not be read" pass.
- **Approval:** provisional
- **Basis:** INV-SAFE-01
- **Detail:** [Queries and views](spec/queries-and-views.md#empty-loading-and-failed-lists)

#### REQ-VUE-26: Rows and cards say each thing once, at any width

A list row, tree row or board card MUST NOT repeat the note's name, and shows its folder only when it is in one. A list or tree narrower than its columns need MUST put the fields under the name. A list row's fields that do not fit one line MUST wrap, and the row grows to hold them. A tree row, which has a fixed height, MUST show a field, a folder or a mark whole or not at all, unless it alone is wider than the row.

- **Done when:** The test "names the folder of an entry in one, and nothing for one at the top" passes, and a narrow list is seen with its values whole in the running app.
- **Approval:** provisional
- **Detail:** [Queries and views](spec/queries-and-views.md#rows-and-cards)

#### REQ-VUE-27: A linking note shows the line that links

Each note in the links list MUST show the first line in it that links here, without its Markdown brackets, with the linked name marked. When no note links here the list MUST take no room and no focus, and a click on the blank page under a note's text MUST put the cursor at the end of the text. When the links are read again the list MUST stay where it was scrolled.

- **Done when:** The tests "shows the line that links, with the link marked, reading each note once", "stays where it was scrolled when the index changes, and follows the arrow keys", "keeps an explicit empty state when no source links are present" and "puts the cursor at the end of the text on a click below it, but not beside it" pass.
- **Approval:** provisional
- **Detail:** [Queries and views](spec/queries-and-views.md#linking-notes)

#### REQ-VUE-28: Search results are grouped by note, with the words marked

Search MUST show each note once, with its matching lines under its name, and mark the searched words. Up and Down MUST move through the results across notes.

- **Done when:** The test "groups the lines of one note under its name and marks the words" passes.
- **Approval:** provisional
- **Detail:** [Queries and views](spec/queries-and-views.md#search-results)

#### REQ-VUE-29: A view's controls are icons with names

The controls above a saved view (columns, sort, reset and save) MUST show an icon in place of words, and each MUST carry its name for screen readers and in the tooltip. A view block's save button follows the same rule.

- **Done when:** The test "shows each view control as an icon with its name" passes, and the controls and their menus are seen in the running app.
- **Approval:** provisional
- **Detail:** [Queries and views](spec/queries-and-views.md#view-controls)

#### REQ-VUE-30: The links panel lists the notes a note links to

The links panel MUST list, once each, the notes the open note links to, and MUST mark a link that matches no file. Choosing a marked one MUST offer to create that note and MUST NOT create it unasked. A read-only vault offers no creation.

- **Done when:** The tests `outgoing_links_name_the_note_and_mark_the_missing_ones`, "lists each linked note once, marks the missing ones and offers to create them" and "offers no creation in a read-only folder" pass, and a missing note is created from the panel in the running app.
- **Approval:** provisional
- **Detail:** [Queries and views](spec/queries-and-views.md#notes-linked-to)

#### REQ-VUE-31: A view's controls take the theme

The buttons, checkboxes and menus of a saved view MUST be drawn from the theme's values, none with the system's own look, and an open menu MUST end inside its panel. A menu MUST close on Escape, on a press outside it, and when the other menu opens.

- **Done when:** The tests "ends an open menu inside its panel" and "closes a view menu on Escape, on a press outside and when the other one opens" pass, and the menu is seen under a theme in the running app.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Queries and views](spec/queries-and-views.md#view-controls)

#### REQ-VUE-32: A list and a table can be swapped on screen

A list view MUST offer to be drawn as a table, and a table as a list, without writing anything or running the query again. "Save as view" MUST keep the kind shown. No other kind may be saved in place of a list or table.

- **Done when:** The tests "draws a list as a table without writing, and save keeps what is shown" and `saving_an_expression_panel_resolves_its_source_from_the_layout` pass.
- **Approval:** provisional
- **Basis:** INV-SAFE-01
- **Detail:** [Queries and views](spec/queries-and-views.md#view-controls)

#### REQ-VUE-33: A list or a table can be narrowed by typing

A list or a table view MUST offer a box whose text narrows its rows to those whose note folder and name, or a value in a shown column, holds it, in either letter case. The core MUST search every row of the view, not only the page on screen. The text MUST be plain text of at most 256 characters, never read as a formula, and MUST NOT be written or saved with a view.

- **Done when:** The tests `a_filter_keeps_the_panel_rows_that_hold_its_text` and "narrows a list by typed text through the core, and closing the box restores it" pass.
- **Approval:** provisional
- **Basis:** INV-SAFE-01
- **Detail:** [Queries and views](spec/queries-and-views.md#view-controls)

#### REQ-VUE-34: A view can be put in a note without typing its spec

A command SHOULD ask for a view's kind and what that kind needs, and write the `view` block into the open note at the cursor. It MUST NOT write when a needed answer is missing.

- **Done when:** `the_blocks_the_insert_dialog_writes_are_read` and "insert a view" (`app/src/features/views/InsertViewDialog.test.tsx`) pass.
- **Approval:** provisional
- **Detail:** [Queries and views](spec/queries-and-views.md#view-controls)

### EDT: Editor and inspector

#### REQ-EDT-01: Paste and drop images

A pasted or dropped PNG, JPEG, GIF, or WebP MUST be saved in the note's folder and linked as `![[name]]`. Saving MUST NOT replace a file, and the name MUST be one no other file in the vault has. The characters `#`, `^`, `|`, `[` and `]`, which would break the link, MUST be replaced in the saved name. A paste that also carries text MUST paste the text. A file over 25 MiB, and any save in a read-only vault, MUST be refused with nothing written. An image pasted or dropped into a read-only note MUST be refused with a notice.

- **Done when:** the `attachment` tests in `notes-core` (with `an_attachment_name_loses_what_would_break_its_embed`) and `imageInsert.test.ts` pass, and dropping an image, dragging a block, and dragging a layout panel work by hand on each system (INV-PLAT-01).
- **Approval:** approved

#### REQ-EDT-02: A note outline

The sidebar MUST offer an outline of the open note's headings, in order and indented by nesting, and choosing one MUST open the note at that line and move focus to its text. The nesting, and the heading the cursor is under, MUST also be exposed to assistive technology. It MUST follow the open note and index updates.

- **Done when:** `Outline.test.tsx` and the sidebar tab tests pass.
- **Approval:** approved
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#outline)

#### REQ-EDT-03: Raw HTML is sanitized

Raw HTML shown in the app MUST pass the sanitizer, which removes active content.

- **Done when:** `sanitizer_removes_active_content`, `sanitizer_drops_only_the_classes_that_cover_the_window` pass.
- **Approval:** approved

#### REQ-EDT-04: The inspector leads with what is set here

The inspector MUST show a scope's own properties first, group more than five inherited or computed ones, and keep unused optional fields behind "Add property". Without any layout, a button over the note MUST open the inspector for that note, and the text MUST NOT move or change width for it. While a `record` panel beside the note shows it, the note MUST NOT show the same properties a second time. Saving a value MUST leave the keyboard focus where the person put it, and an edit made meanwhile MUST wait for the one before it.

- **Done when:** `PropertyInspector.test.tsx`, `PropertyInspector.focus.test.tsx`, `RecordPanel.test.tsx`, and "shows them in a card behind a button, and leaves them to a panel beside the note" in `Editor.test.tsx` pass.
- **Approval:** approved
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#the-inspector)

#### REQ-EDT-05: Required fields wait as empty slots

A `required` or `x-notes.prompt` field with no value MUST show as an empty slot that writes nothing until filled and takes no focus on open.

- **Done when:** `PropertyInspector.slots.test.tsx` passes.
- **Approval:** approved
- **Basis:** INV-PORT-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#the-inspector)

#### REQ-EDT-06: Lists have typed item controls

Array fields MUST show one control per item, typed from the schema's `items`, and MUST keep unsupported item schemas read-only. A list with no item schema MUST be editable when its items are all of one kind.

- **Done when:** `PropertyInspector.list-items.test.tsx` passes.
- **Approval:** approved
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#the-inspector)

#### REQ-EDT-07: Empty link slots offer the right notes

An empty link slot MUST offer the same suggestions and labels as `[[` completion, limited to the predicate's range, and write through the patch path.

- **Done when:** `PropertyInspector.slots.test.tsx` and `a_link_field_with_a_range_finds_the_same_notes_as_the_editor` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#the-inspector)

#### REQ-EDT-08: A shown default can be written

A muted default MUST offer "Set value", which writes it as an authored value in the field's declared storage.

- **Done when:** `PropertyInspector.slots.test.tsx` passes.
- **Approval:** approved
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#the-inspector)

#### REQ-EDT-09: One session per note

Each note MUST have one editing session, and every live view of it MUST converge on that session.

- **Done when:** `mirror.integration.test.ts` passes.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#sessions-and-mirrors)

#### REQ-EDT-10: Typing syncs after a short pause

Live sync MUST send edits after about 150 ms idle, and MUST drop an answer that newer edits have overtaken.

- **Done when:** `liveSync.test.ts` passes.
- **Approval:** approved
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#sessions-and-mirrors)

#### REQ-EDT-11: An edit cannot split a mirrored block

An edit that would split a mirrored block MUST be refused as it happens, and refused while the Comrak checker is not ready.

- **Done when:** `splitCheck.test.ts` passes.
- **Approval:** approved
- **Basis:** INV-PARSE-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#sessions-and-mirrors)

#### REQ-EDT-12: Embedding stops at a repeat

Transclusion MUST stop when a block recurs on its own path.

- **Done when:** The test "mirrors a block of the same note and stops only when that block recurs" passes.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#sessions-and-mirrors)

#### REQ-EDT-13: Mirrors mount near the viewport

Document mirrors MUST mount live within a margin of the viewport and MUST NOT wait for focus; only canvas cards mount on focus.

- **Done when:** `mirror.integration.test.ts` passes.
- **Approval:** approved
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#sessions-and-mirrors)

#### REQ-EDT-14: Live Preview never edits the note

Live Preview MUST change only what is drawn, never the document.

- **Done when:** `livePreview.test.ts` passes.
- **Approval:** approved
- **Basis:** INV-PORT-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#live-preview)

#### REQ-EDT-15: Hidden text is atomic

Replaced ranges MUST be registered with `EditorView.atomicRanges`, on `@codemirror/view` 6.28.5 or later. While a note's properties are hidden, the cursor, a selection made by hand and a person's edits MUST stay out of them.

- **Done when:** `livePreview.views.test.ts` and `frontMatterGuard.test.ts` pass.
- **Approval:** approved
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#live-preview)

#### REQ-EDT-16: Outside changes never clobber typing

A clean note MUST reload an outside change directly, and a dirty one MUST offer a three-way compare.

- **Done when:** `threeWay.test.ts` passes, as does `an_external_edit_pauses_writing_until_the_compare_is_resolved`.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#reload-and-undo)

#### REQ-EDT-17: Undo covers both stores

Undo MUST step through text edits and app value changes in the order done, and undoing a first write MUST remove the value, not unset it. A recently open note opened again MUST get back its undo steps, selection and scroll position. The steps MUST be dropped when its text changed meanwhile.

- **Done when:** `session.undo.test.ts` and "undoes what was typed before another note was opened, and keeps the cursor" in `Editor.test.tsx` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#reload-and-undo)

#### REQ-EDT-18: Wider block widgets wait for real input tests

Block-replacement widgets MUST NOT be expanded until Pinyin and Hangul composition pass on physical WKWebView, WebKitGTK, and WebView2.

- **Done when:** Release gate 4 passes on each platform.
- **Approval:** gated by Physical-device CJK IME gate
- **Basis:** INV-PLAT-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#live-preview)

#### REQ-EDT-19: A link never replaces the app

A click on a link in rendered note HTML MUST NOT navigate the app's window. A web or mail address (`http`, `https`, `mailto`) MUST open in the system's default app, no other scheme is opened, and the window itself MUST refuse to load any page but the app's own.

- **Done when:** `linkGuard.test.ts` and `only_the_apps_own_page_may_load` pass, and in the running app a click on a web link in a canvas card opens the browser and leaves the app in place (INV-PLAT-01).
- **Approval:** approved

#### REQ-EDT-20: A note cannot take an app id

Every id in note HTML MUST carry the prefix `user-content-`, as MUST every link and attribute that names one, and no app element's id may start with it. A wikilink's target names a note or heading, not an id, and stays as written.

- **Done when:** `note_ids_are_prefixed`, `in_note_anchor_links_follow_the_prefixed_ids`, `attributes_that_name_an_id_are_prefixed_with_it`, `a_wikilink_to_a_heading_of_the_same_note_keeps_its_target` and `a_markdown_article_keeps_its_footnote_links` pass.
- **Approval:** approved

#### REQ-EDT-21: Note styles stay inside the note

Styles that a note sets on its own HTML MUST NOT paint outside the note that shows it.

- **Done when:** `noteContainment.test.mjs` passes.
- **Approval:** approved

#### REQ-EDT-22: Indented text keeps its indent

Wrapped lines of text that starts with spaces or tabs MUST start where its first line starts, with the cursor in it or not. A roman numeral up to three spaces short of the numeral before it MUST be drawn in line with that one. Neither may change the file, or make a list of text that Markdown does not read as one.

- **Done when:** "keeps the indent of a paragraph on its wrapped lines", "lines up roman numerals that are a few spaces out, and shows real nesting" and "keeps one indent per line as the cursor moves and the text changes" pass.
- **Approval:** provisional
- **Basis:** INV-PORT-01, INV-PARSE-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#indented-text)

#### REQ-EDT-23: Tables are edited in place

A click on a cell of a drawn table MUST open that cell for typing where it is, and the table and its other cells MUST stay drawn. Typing MUST write only that cell's text, a bar as `\|`, and every other byte of the note MUST stay as written, except a bar the row needs to stay the same row. What is typed MUST be in the note's text at once, except that a composition is written when it ends. It MUST never be written to a cell that has moved or gone. Rows and columns MUST be added and removed by mouse and by keyboard, each as one step to undo. A note that cannot be edited MUST offer none of this. The cell's box MUST be an ordinary text field inside the table's widget, and no more text may be replaced by widgets than before (`REQ-EDT-18`).

- **Done when:** `tableEdit.test.ts`, `tableWidget.test.ts` and `comrak_splits_table_rows_as_the_editor_does` pass, and a cell is edited in the running app.
- **Approval:** provisional
- **Basis:** INV-PORT-01, INV-SAFE-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#tables)

#### REQ-EDT-24: Typing keys leave Markdown other apps read the same

The key that starts bold or italic text MUST also end it, leaving no stray marks. Tab MUST put a list item under the one above it and Shift+Tab MUST bring it back, with the indent and numbers that standard Markdown needs to nest it. Enter on an empty item MUST leave one level of the list and add no gap.

- **Done when:** `listKeys.test.ts` and "steps over the closing mark after typing, and leaves no stars behind" pass.
- **Approval:** provisional
- **Basis:** INV-PORT-01
- **Detail:** [Editor and inspector](spec/editor-and-inspector.md#keys-for-formatting-and-tasks)

### WRK: Workbench and styling

#### REQ-WRK-01: Jump to a note from the keyboard

The command `note.open` ("Go to note", `Mod+K`) MUST open the palette on the folder's notes, matched by name or alias as the person types, and Enter MUST open the selected one. `Mod+P` MUST still list only commands.

- **Done when:** the "go to note" tests in `CommandPalette.test.tsx` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#commands-and-keys)

#### REQ-WRK-02: The file tree stays virtualized

The file tree MUST render only the rows near the viewport.

- **Done when:** `app/src/features/file-tree/FileTree.test.tsx` passes.
- **Approval:** approved

#### REQ-WRK-03: Layouts are declared files

Layouts MUST be pane trees in `.notes-app/layouts/` over the closed panel kinds, and unknown members MUST survive a read. A canvas MUST have one panel kind, `canvas`; a saved view of kind `graph` opens in it.

- **Done when:** `parses_nested_layouts_and_retains_unknown_members`, `appendix_b_layout_tree_loads_with_required_panel_members`, `optional_panel_defaults_and_kind_specific_bindings_are_stable` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-04: The app works with no layout

With no layout or keymap, or only invalid ones, the app MUST open a usable fallback workspace.

- **Done when:** `Workspace.test.tsx` passes.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-05: Panel IDs are stable without being written

A panel MAY omit `id` and `name`, and MUST then get the same ones at every load from its place in the tree.

- **Done when:** `layout_panel_view_reads_expression_from_layout_file_and_rejects_unknown_ids`, `accepts_the_long_ids_the_layout_loader_generates` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-06: Following focus does not take it

A `follow_focus` panel MUST track the last focused editor's note without taking keyboard focus.

- **Done when:** `track the last focused editor's note without taking keyboard focus` moves between editors and checks the panel's note and the focused element.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-07: Problems need no view file

One Problems panel (`diagnostics`) MUST list diagnostics, conflicts, identity reviews and theme warnings, with a filter for each of the last three, and MUST work without a saved view. No other panel or popup lists them. The command `show-problems` ("Show problems") MUST open it under any layout without writing a layout file, and a diagnostic row that names a note MUST open that note.

- **Done when:** `diagnostics_panel_is_a_supported_builtin_panel_kind` passes, as do `ProblemsPanel.test.tsx`, `ConflictList.test.tsx` and the tests for the command in `Workspace.test.tsx`.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-08: Layout edits lose nothing

A layout write MUST keep unknown members and key order, refuse a stale revision, and never write a layout the reader rejects.

- **Done when:** `layout_saves_preserve_unknown_members_and_reject_stale_revisions`, `layout_edits_reject_new_reader_diagnostics_but_keep_existing_ones`, `layout_edit_noop_keeps_the_original_bytes` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-09: Resizing stays on the device

Resizing a pane in the workbench MUST change device-local sizes, not the layout file. Only the Layout editor (`REQ-WRK-26`) writes sizes to the file.

- **Done when:** The test "stores resized split weights in device-local workspace state" passes.
- **Approval:** approved
- **Basis:** INV-SYNC-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-10: Your keys beat the built-ins

`keymap.json` MUST override built-in bindings; a `when` with more atoms MUST beat one with fewer, and a later entry MUST win a tie.

- **Done when:** `commands.test.ts` passes.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#commands-and-keys)

#### REQ-WRK-11: When clauses use a closed set

`when` MUST accept only `panel:<kind>`, `selection`, `dirty`, `clean`, and `schema:<id>`, each negatable, and `schema:` MUST be true for every schema the focused note matches.

- **Done when:** `keymapWhen.test.ts` passes.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#commands-and-keys)

#### REQ-WRK-12: Constructors come from schemas

New-note constructors MUST come only from declared schema recipes and MUST NOT overwrite an existing file.

- **Done when:** `schema_files_contribute_only_declared_constructor_recipes`, `constructor_creation_keeps_two_racing_actions_from_overwriting_each_other`, `a_new_note_gets_the_same_file_name_however_its_accents_were_typed` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#constructors)

#### REQ-WRK-13: Theme tokens apply whole and readable

Theme tokens MUST come from files, apply only when the whole theme is valid, and fall back when text contrast cannot be met. A theme MAY give dark its own colors, and then each set MUST be checked against its own appearance. Besides colors and text, a theme MAY set the typefaces, shapes, shadow, spacing and window margin, each within fixed bounds, so that a theme need keep nothing of the built-in look. Selection and link colors MUST follow the theme's accent. A theme MAY paint parts of the window with gradients, blur and shadows, written with a listed set of CSS words so that no value can name a file or an address. Text over a gradient or a see-through paint that is hard to read MUST be reported and MUST NOT refuse the theme.

- **Done when:** `invalid_theme_files_never_apply_partial_tokens`, `shipped_base_palette_passes_every_contrast_pair`, `unrepairable_text_foreground_falls_back_without_partial_tokens`, `each_part_of_a_theme_is_checked_against_its_own_appearance`, `a_theme_sets_typefaces_ornament_and_shapes_within_bounds`, `a_theme_value_cannot_name_a_file_or_an_address`, `text_over_a_hard_to_read_paint_is_reported_and_not_refused` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-14: Line heights do not move

Styling MUST NOT change a Live Preview line height between cursor states.

- **Done when:** `lineBoxes.test.ts` passes, as does `text_size_above_the_fixed_line_height_boundary_falls_back_with_a_diagnostic`.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-15: Visual rules set named tokens

`[[style]]` rules MUST set only `--rule-*` tokens from a closed list, and an invalid value MUST be reported.

- **Done when:** `style_shapes_targets_keys_and_values_are_closed_and_typed`, `values_must_be_valid_css_for_their_property`, `a_value_left_open_is_refused` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-16: Style tags are bounded names

`style_tag` MUST put at most 8 tags matching `^[a-z][a-z0-9-]{0,31}$` into `data-style`.

- **Done when:** `matching_style_tags_accumulate_in_order_deduplicate_and_stop_at_eight`, `style_tag_names_are_validated_without_dropping_the_other_tokens` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-17: Scoped styles stay in their scope

Styles for view blocks and canvas cards MUST NOT leak between scopes, with or without `@scope` support.

- **Done when:** `scopeIsolation.test.ts` passes.
- **Approval:** approved
- **Basis:** INV-PROG-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-18: Window materials are opt-in

`--window-material` MUST default to `none` and MUST fall back to `none` when unavailable, unreadable, or when reduced transparency is on.

- **Done when:** `unavailable_materials_and_reduced_transparency_resolve_to_none`, `unknown_window_material_reports_info_and_falls_back_to_none` pass, as does `material.test.ts`.
- **Approval:** approved
- **Basis:** INV-PROG-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-19: Custom CSS is filtered before use

`free-form.css`, and the stylesheet the chosen theme brings as `themes/<id>.css`, MUST reach the renderer only as text the core has parsed and filtered, with every remote address removed, and a file over 256 KiB MUST be skipped whole. Where both speak, `free-form.css` MUST win, and both MUST win over every style of the app but the protected rules. A theme's file that cannot be used MUST be reported by its own path and left out without holding back `free-form.css`.

- **Done when:** `permits_data_and_theme_asset_urls_but_drops_other_addresses`, `decodes_escaped_url_functions_and_rejects_dynamic_addresses`, `skips_an_oversized_stylesheet_whole`, `the_chosen_theme_brings_its_own_file_in_front_of_the_vaults` and `a_themes_file_is_filtered_reported_by_name_and_never_takes_the_vaults_down` pass, as do "goes into the last layer, and a new version replaces it" in `freeFormCss.test.ts` and "keeps every feature's styles in a declared layer" in `layers.test.mjs`.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-20: Custom CSS is off until this device turns it on

`free-form.css` and a theme's stylesheet MUST apply only when this device has enabled custom CSS outside the vault.

- **Done when:** `a_missing_or_off_switch_applies_nothing_whatever_the_file_holds` and `an_invalid_switch_keeps_the_css_off_and_can_be_repaired` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-21: Custom CSS cannot lock you out

Protected rules MUST keep the workbench and command palette visible and line metrics fixed, and safe start, the CLI, and a boot guard MUST each be able to turn custom CSS off.

- **Done when:** `freeFormProtection.test.mjs` and `heightCheck.test.ts` pass, as do `a_safe_start_applies_nothing_and_writes_nothing`, `a_start_that_never_became_ready_turns_the_css_off`, `a_failed_start_with_a_version_that_worked_before_changes_nothing` and `css_commands_switch_the_device_and_check_the_file`.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-22: Custom CSS has named hooks

The app MUST put the `data-part` and `data-panel-kind` hooks on its parts.

- **Done when:** `styleHooks.test.tsx` passes, as does "names the dock and each tab that Dockview draws, for a person's own CSS" in `DockArea.test.tsx`.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-23: The style maker touches only its block

A style maker write MUST change only its own marked block, and MUST write nothing while a marker is unpaired.

- **Done when:** `text_outside_the_markers_and_custom_blocks_is_untouched_by_a_write` and `an_unpaired_marker_gives_css_maker_unbalanced_and_blocks_every_write` pass, as does `the_first_change_moves_the_blocks_and_keeps_a_copy_of_the_stylesheet`, which moves look blocks out of the file.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-25: The interface uses plain words

Interface text MUST say "relation", "type", and "property", and MUST NOT say "predicate", "ontology", "facet", or "assertion". File keys and diagnostic codes keep their names. Layouts MUST have one way to the JSON editor: the Layout editor's "Edit as JSON" button or its command.

- **Done when:** `wording.test.mjs` and `has one command for the JSON editor, which the Layout editor's button uses too` pass, as does "opens the layout's file in the JSON editor from its menu" in `Arrange.test.tsx`.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-26: A layout can be drawn

The app MUST let you build a whole layout by drawing on the window: divide it anywhere with no grid, fill each space with panels or saved views, move a space to any side of the window or of another space, and swap, or rub out what is there. It MUST show the window itself while you do, and what a drop would make before you let go. Each change MUST save itself as one layout edit under `REQ-WRK-08` and MUST be undoable, also after the Layout editor is closed and opened again while the app runs, unless the file has changed since. A change made outside the Layout editor MUST NOT be overwritten. The Layout editor MUST be able to name a panel's tab and set whether it follows the open note. Everything drawing does MUST also have a way that needs no dragging. It MUST start with a few things to do, and keep the rest behind one "More". One press MUST put the layout back as it was when the Layout editor opened. The way out of the Layout editor MUST be on screen at every window size the app allows. Its motion MUST NOT delay a press, and MUST stop with reduced motion.

- **Done when:** `Arrange.test.tsx` (with "starts with a few things to do, and keeps the rest behind More", "moves a space beside another or to a side of the window, by dragging and by pressing", "puts the window back as it was when it opened, and Undo takes that back", "says on the help line what is picked" and "names a tab and says whether it follows the open note"), `arrangeTree.test.ts`, and `drawing.test.ts` pass, as do `arranging_moves_panels_with_their_ids_and_keeps_unknown_members`, `an_arrangement_that_copies_or_invents_a_part_changes_nothing`, and `an_arrangement_of_a_file_that_changed_is_a_conflict`, and `a_side_of_the_window_moves_to_another_side_whole`.
- **Approval:** approved
- **Basis:** INV-OPEN-01, INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layout-editor)

#### REQ-WRK-27: Sidebar lists can stand alone

A layout MUST be able to hold search, tags, the outline, and the links to a note as panels of their own (`search`, `tags`, `outline`, `links`). While one of them is on screen, the Files panel and the foot of the open note MUST leave out the same list, and MUST show it again when that panel goes.

- **Done when:** `StandalonePanels.test.tsx`, "opens the folded dock that holds it, and says when there is none", and `sidebar_lists_are_panel_kinds_that_need_nothing_chosen` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-28: Spaces fold, fill the window, and make room

Any panel's space MUST be able to fill the window and go back. A space MUST be able to fold to a strip that shows its names, as long as another space in its row or column stays open, and choosing a name MUST open it at its earlier share. When the window is so narrow that the middle would be under 360 pixels wide, or under what the spaces the layout puts side by side need (230 pixels each, the kept width for a space that keeps one, and nothing for a space that holds only lines, ornaments or buttons), the side docks MUST fold by themselves, the right one first, until it is not, and MUST open again when there is room. A side dock opened by hand in a narrow window MUST stay open. Folded spaces MUST be remembered on this device only. None of this MUST change the layout file or this device's saved sizes.

- **Done when:** `dockRoom.test.ts`, "lets one space fill the window, and shows them all again", "folds a side that leaves the middle too narrow, and keeps it open once asked", `spaceSizes.test.ts`, "remembers the strip on this device, and opens it when its name is chosen", and `folded_spaces_are_device_local_and_old_state_has_none` pass.
- **Approval:** approved
- **Basis:** INV-SYNC-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-29: A space can keep its size

A layout file MUST be able to say that a space or dock keeps a width or height in pixels (`keep`). When the window changes size, that space MUST keep it while the others stretch in their own proportion, unless they would get too small. Dragging such a space MUST change the pixels on this device only (`REQ-WRK-09`), and a change of the window MUST NOT be saved as a size somebody chose. The Layout editor MUST offer it for every space beside another.

- **Done when:** `fitSizes.test.ts`, `spaceSizes.test.ts`, "stays as wide in another window, and remembers a drag in pixels on this device", "has a space keep its width, and stretch again", `a_space_can_keep_its_size_and_an_unusable_one_is_reported`, `arranging_writes_the_sizes_spaces_keep_and_leaves_the_rest_of_keep_alone`, and `kept_sizes_are_device_local_and_must_be_usable` pass.
- **Approval:** approved
- **Basis:** INV-SYNC-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-30: A single note can have its own look

A person MUST be able to choose a look for one note without writing CSS: typeface, a typeface for the headings, text size, line spacing, text width, colors, weight, space around the text, border, graphics, and one of the folder's themes. A theme chosen for a note MUST change that note alone and MUST leave nothing of the window's theme in it, MUST follow the window's light and dark, and MUST lie under the look's own values. While that theme is missing or does not load, the note MUST show the window's theme, the choice MUST be kept, and the problem MUST be listed. Changes MUST show on the note itself and MUST be undoable. A look is a named set of values in `looks.json` (`REQ-WRK-59`). The catalog MUST record which note has which look by the note's ID, so that the look follows a rename, and it MUST NOT be a property of the note or be written into its Markdown. A look MAY be given to several notes. Colors MUST NOT be limited to a list, and a color that is hard to read MUST be pointed out and MUST NOT be refused. `data-style` on the open note MUST carry the note's look after the tags its rules give it.

- **Done when:** `LookPanel.test.tsx`, `color.test.ts`, "carries the tags of rules and the note's own look, and says when the look sets colors or a typeface" in `Editor.test.tsx`, `a_look_is_kept_with_colors_for_dark_and_leaves_when_empty`, `a_look_stays_out_of_the_note_and_follows_a_rename`, `a_note_with_only_a_look_is_asked_about_when_it_is_moved_outside_the_app`, `a_checkpoint_keeps_the_newest_look_of_each_note`, `a_note_takes_a_theme_from_its_look_while_that_theme_loads`, `only_a_note_can_name_a_theme_and_not_for_dark_alone`, "gives the note one of the folder's themes, and says when that theme is gone" in `LookPanel.test.tsx`, "wears the theme the note's look names while that theme loads" in `NoteView.readOnly.test.tsx`, and "draws a note's theme inside that note alone, each appearance's colors with the window's" in `apply.test.ts` pass.
- **Approval:** approved
- **Basis:** INV-IDX-01, INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#a-look-for-one-note)

#### REQ-WRK-31: Spaces and lines can have their own look

A person MUST be able to choose a look for one space of a layout without writing CSS, with the same controls and the same undo as for a note (`REQ-WRK-30`). A line between two spaces, or beside a dock, MUST be able to have its own thickness, style, and color. The layout file MUST hold a line's style and the name of a space's look, and what the look is MUST be in `looks.json` (`REQ-WRK-59`). How every space looks is the theme's to say (`REQ-WRK-35`). A change of look or line MUST NOT reopen the panels or change their sizes. The Layout editor MUST keep both when spaces move. A value that cannot be used MUST be reported, and that part is drawn as usual.

- **Done when:** `spaceDress.test.ts`, "styles the note's space, and undoes it where it was made", "styles a line, and undoes it", "projects the selected registry layout, reloads a refreshed document, and returns to fallback", `a_space_can_have_a_look_and_a_line_its_own_style`, `a_look_is_given_to_a_space_and_taken_away`, `arranging_writes_lines_and_leaves_looks_on_their_spaces`, and `the_app_writes_the_css_and_dark_replaces_light` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01, INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#a-look-for-spaces-and-lines)

#### REQ-WRK-32: A layout can hold buttons and headings

A layout MUST be able to hold a row of buttons (`buttons`) and a line of text (`heading`). A button MUST run one command from the registry, go to one layout or open one menu, and MUST say so when that command or layout does not exist. It MAY show a picture in place of its words, which then stay as its name. A menu MUST hold only commands, layouts and the app's lists of saved views, layouts and extension commands, and MUST show an entry that cannot be used now as one that cannot. A layout MUST be able to say what the menus on the folder's name and over a note hold. Which buttons there are and what they say MUST come only from the layout file. Pressing one MUST NOT take the focus from what the command acts on. While the Layout editor is open a button MUST NOT be pressable. The Layout editor MUST offer both without editing JSON, and a space drawn too thin to stretch MUST keep its size, so that a thin strip can hold them.

- **Done when:** `ButtonsPanel.test.tsx` (with "cannot be pressed while the Layout editor is open"), "puts a heading and buttons in a space, and says what they do", "keeps the size of a space drawn too thin to stretch", "changes the buttons beside the folder's name, starting from the app's own", "changes the menu over a note, starting from the app's own", "gives a button an icon or a menu of its own", "shows one row for each button, opens one at a time, and puts them in another order", `NoteMenu.test.tsx`, `a_button_can_open_a_menu_and_a_menu_can_hold_a_list`, "shows the buttons the layout names in their place, and no new note in a read-only folder", `buttons_and_a_heading_are_panels_and_a_bad_button_is_reported`, and `the_buttons_beside_the_folder_name_come_from_the_layout` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-33: A plain look is built in, and shipped typefaces are not fetched

The look built into the app MUST be plain: neutral surfaces, one accent, the device's own typefaces, and no marks or glow. It MUST exist in light and dark with the contrast of `REQ-WRK-13`, and text selected in a note MUST keep that contrast. The typefaces the app ships for themes and looks to name MUST ship with their licenses and MUST NOT be fetched. A mark that color alone would carry MUST have a shape or a weight as well. A theme, a look, or the vault's own CSS MUST be able to replace all of it, and a typeface chosen for a note or for all notes MUST reach the headings too.

- **Done when:** `tokens.test.mjs`, "takes its color from the theme, with the keyboard in the note or elsewhere" in `selection.test.ts`, `contrast_reference_matches_the_shipped_light_and_dark_tokens`, `a_font_only_theme_uses_the_readable_shipped_base_palette`, `a_theme_sets_heights_small_corners_lines_and_marks`, "flags the words a theme chooses, and has the long lists measure their rows again" in `apply.test.ts`, and "carries the tags of rules and the note's own look, and says when the look sets colors or a typeface" in `Editor.test.tsx` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#the-built-in-look)

#### REQ-WRK-34: A picture button says its name

A control that shows a picture and no words MUST have an accessible name, and the app MUST show that name when the control is pointed at or reached with the keyboard, with the key where the control runs a command that has one. The name shown MUST be dismissible with Escape without moving the pointer or the focus, MUST stay while the pointer is on it, and MUST stay until the pointer or the focus leaves.

- **Done when:** `tooltip.test.tsx` and `names.test.mjs` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#names-for-picture-buttons)

#### REQ-WRK-35: The style panel is made of icons, and a theme styles the parts of the window

The panel that changes a look MUST have its own place beside what it styles and MUST NOT cover it on a wide window. Its controls MUST be icons, each with a name that shows on hover and on focus and that a screen reader reads, and one control MUST be open at a time. A theme MUST be able to say how every space, the tabs, the status bar, and the menus look: text, text color, border, corners, and space inside, with colors of their own for dark. The theme editor (`REQ-WRK-55`) MUST offer these without editing a file. What a theme does not say about a part MUST look as before.

- **Done when:** "has a name for every picture, and one control open at a time" and "gives headings a typeface of their own, and puts graphics on the note" in `LookPanel.test.tsx`, "sets how one part of the window looks" in `ThemeEditor.test.tsx`, "flags what a theme says about parts of the window, so only those rules apply" in `apply.test.ts`, `styleHooks.test.tsx`, `a_theme_says_how_each_part_of_the_window_looks`, and `a_note_can_have_its_own_headings_and_graphics` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#the-parts-of-the-window)

#### REQ-WRK-36: The window and its menus work from the keyboard

Commands MUST move the focus to the next and the previous part of the window (`F6` and `Shift+F6`), also while typing, and a part MUST give the focus back to what had it there. A context menu MUST open from the pointer and from the keyboard (`Shift+F10` or the Menu key), MUST be walkable with the arrow keys, `Home`, `End`, and first letters, MUST say which items are on and which cannot be used, and on closing with `Escape` MUST give the focus back.

- **Done when:** `regions.test.ts` and `ContextMenu.test.tsx` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#moving-and-menus-by-keyboard)

#### REQ-WRK-37: The focus outline and reduced motion are guarded

While the vault's CSS is applied, the app MUST keep an outline on what has the keyboard focus, and when the system asks for reduced motion the app MUST stop animations and transitions, whatever that CSS says. Each guard MUST be a switch of this device, kept outside the vault, that starts on and that a command turns off and on.

- **Done when:** `freeFormProtection.test.mjs` and `guards.test.ts` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Free-form CSS](free-form-css.md#13-cascade-and-protected-rules)

#### REQ-WRK-38: The palette finds a command from a few letters

The command palette MUST match typed text against the start of a command's words and their first letters, not only a run of its title, MUST list the better match first and, among equals, the command used last on this device, and MUST show a command's icon where the command has one. It MUST list one command for each saved view and each layout of the folder, by the name its file gives, that opens the view or goes to the layout without a change to any file.

- **Done when:** `rank.test.ts`, `CommandPalette.test.tsx`, "lists each by the name in its file, and runs it" in `commands.test.ts` and "draws the rows for the open note, and opens the one that is clicked in place of the dialog" in `CanvasDialog.test.tsx` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#finding-a-command)

#### REQ-WRK-39: An empty window says what to do next

With no folder open, and in a note pane with no note, the app MUST offer the next commands as buttons with the keys in effect for them, taken from the command registry, and MUST NOT offer a command that writes in a read-only folder. With no folder open it MUST also offer to create a new folder and open it, and MUST NOT replace anything that already has that name.

- **Done when:** `StartActions.test.tsx`, `NoteView.landmarks.test.tsx`, and `makes_a_new_folder_and_refuses_a_taken_name` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#where-to-start)

#### REQ-WRK-40: Icon names can be shown

A command MUST turn on and off the name written beside each picture button. A shown name MUST NOT cover another control or its text. It MUST be a switch of this device that starts off.

- **Done when:** `iconNames.test.ts` and "let a shown icon name set the width of its button" in `tokens.test.mjs` pass.
- **Approval:** approved
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#names-for-picture-buttons)

#### REQ-WRK-41: A layout says where a note keeps its properties

An `editor` panel MUST be able to say where its notes show their properties: in a card behind a button, above the text, below the text, in a strip along the bottom, or not at all. The Layout editor MUST offer these without editing JSON. In every place the values MUST be changed as in the inspector (`REQ-EDT-04`). A note whose properties are not shown MUST still open them when the command asks. The strip MUST leave the text most of the note, whatever else it has to show, and every part of it MUST be reachable with the keyboard. A place that is not one of these MUST be reported, and the card is used.

- **Done when:** "puts them where the layout says, and opens the card for hidden ones when asked" in `Editor.test.tsx`, "chooses where a note keeps its properties" in `Arrange.test.tsx`, "tells a note's panel where the properties go, and says nothing of it otherwise" in `layoutProjection.test.ts`, "leaves the text most of the note, and scrolls what does not fit" in `record.styles.test.mjs`, "lets the keyboard stop on each part that scrolls by itself along the bottom, and only there" in `RecordPanel.test.tsx`, and `a_note_says_where_its_properties_go_and_an_unknown_place_is_reported` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-42: You can go back and forward

The app MUST let you go back to the note you were on before, and forward again, from the keyboard, from the mouse's side buttons where the system passes them to the app, and from controls on the bar over the note. A renamed or moved note MUST keep its place, and a note that can no longer be opened MUST be passed over. The history MUST NOT be written to the vault and MUST NOT carry over to another folder.

- **Done when:** `noteHistory.test.tsx` passes.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#commands-and-keys)

#### REQ-WRK-43: A piece of a layout can float over the window

A layout MUST be able to hold pieces that lie over the window and take no room from its spaces. A piece MUST be able to be anywhere, at any size from 40 by 16 pixels, and to overlap others, and nothing MUST snap it. A new piece MUST NOT hide one already there while there is room beside it. It MUST stay inside the window when the window shrinks. It MUST hold what a space holds and take a look as a space does. The Layout editor MUST lift a space into a piece, move a piece by pointer and by keyboard, size it from any side or corner, take its place and size as typed numbers, and put it back, without editing JSON. A piece that cannot be used MUST be reported and left in the file as written.

- **Done when:** `floating_pieces_are_read_and_a_bad_one_is_reported`, `arranging_lifts_a_panel_over_the_window_and_puts_it_back`, `FloatingPieces.test.tsx`, "floats what a space holds, moves and sizes it, and puts it back", "lays a new piece over the window, and gives it a frame", "sizes a piece from any side, and takes its place and size as numbers" and "puts each new piece a step aside from the ones already there" in `Arrange.test.tsx`, "moves only what was pulled, and stops at the least size and at the window" and "steps up and to the left when there is no room below, and stays in the window" in `arrangeTree.test.ts`, and "draws a floating piece over the spaces and brings its panel forward when asked" in `Workspace.test.tsx` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01, INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#floating-pieces)

#### REQ-WRK-44: A layout can hold words, pictures, lines and ornaments

A layout MUST be able to hold a few lines of plain text (`text`), an image of the folder (`picture`), a rule (`line`) and a drawn shape (`ornament`). What each shows MUST come only from the layout file. Text MUST NOT be read as markup, and a picture MUST NOT come from outside the folder. The Layout editor MUST offer all four without editing JSON.

- **Done when:** `Pieces.test.tsx`, "says what a text, a line and an ornament show" in `Arrange.test.tsx`, and `text_pictures_lines_and_ornaments_are_read_and_a_wrong_one_is_reported` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01, INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-45: The status bar can be moved and changed

A layout file MUST be able to say that the status bar is at the top, at the bottom, or hidden, which of its items show and in what order, and to add buttons to it. The app MUST offer the place, the items, and their order without editing JSON, and every change of place or items MUST have a command. Errors, warnings, and unsaved notes MUST show wherever the bar is set, hidden included. A value that cannot be used MUST be reported, and that part is left to the app. A change of the status bar MUST NOT reopen the panels.

- **Done when:** `statusSetting.test.tsx`, `the_status_bar_setting_is_read_and_what_cannot_be_is_reported`, and `the_status_bar_is_moved_and_put_back_keeping_what_this_version_does_not_know` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01, INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#status-bar)

#### REQ-WRK-46: A layout can name its theme

A layout file MUST be able to name a theme, and while that layout is in use the app MUST draw with that theme ahead of the person's own choice. Switching to a layout that names none MUST give their choice back. A theme that is missing or cannot be read MUST leave the app's own look and be reported, and the layout MUST still open. A change of theme MUST NOT reopen the panels. Copying a layout MUST give the copy its own copy of the theme it names, with the theme's stylesheet, and of the space looks it uses, so that changing the copy leaves the first as it was.

- **Done when:** `layoutDesign.test.tsx` `a_layout_names_a_theme_and_hides_the_note_bar`, and `a_copied_design_has_its_own_theme_and_space_looks` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01, INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#a-layout-as-a-whole-design)

#### REQ-WRK-47: A layout can hide the bar over a note

A layout file MUST be able to hide the bar over its notes, and a command MUST hide and show it. A hidden bar MUST come back while it holds something to act on, such as a note that cannot be saved.

- **Done when:** `layoutDesign.test.tsx`, `noteBar.test.mjs`, and `a_layout_names_a_theme_and_hides_the_note_bar` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01, INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#a-layout-as-a-whole-design)

#### REQ-WRK-48: Floating pieces can be worked on together

In the Layout editor a person MUST be able to pick several floating pieces, group and ungroup them, line them up, space them out, change which lies on which, and duplicate, copy and paste them, each with a button that has a name and most with a key. A group MUST be saved in the layout file, MUST be picked, moved and removed as one, and MUST NOT hold another group. Nothing snaps while a piece is dragged.

- **Done when:** "picks several pieces, groups them, moves them as one, and copies them with the keys" in `Arrange.test.tsx`, `groups.test.ts`, and `a_group_is_kept_with_its_pieces_and_a_new_piece_takes_the_look_it_copies` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#floating-pieces)

#### REQ-WRK-49: Floating pieces can be locked, hidden and listed

A floating piece MUST be able to be locked, so that the Layout editor does not move, size or remove it by acting on it, and hidden, so that it is not shown and stays in the layout file. The Layout editor MUST list the floating pieces from the top one down, hidden ones too, and each MUST be able to be picked, locked and hidden from that list. A locked piece MUST hold its group still.

- **Done when:** "locks a piece where it is, hides it, and brings it back from the list" in `Arrange.test.tsx`, "holds a whole group still when one of it is locked, and copies come unlocked and shown" in `groups.test.ts`, and `a_locked_or_hidden_piece_is_written_so_and_stays_in_the_file` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01, INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#floating-pieces)

#### REQ-WRK-50: A folder gets no design unless the person makes one

Opening a folder MUST NOT write a theme or a layout into it: a folder with neither shows the built-in look and layout. A `layouts.json` that names a layout MUST open the folder in that layout, and MUST leave a later choice alone. Theme and layout files that a folder already holds are the person's and MUST NOT be changed or removed.

- **Done when:** `opening_an_empty_folder_saves_no_theme_or_layout`, and "opens in the layout the folder names, and leaves a later choice alone" in `vault.test.ts` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01, INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#the-layout-a-folder-opens-in)

#### REQ-WRK-51: Open notes can be kept in tabs

Opening a note MUST take the place of the note in front, unless the person asks for a new tab: from a link or a file with Ctrl or Cmd or the middle button, or from the file's menu. The tabs MUST show once two or more notes are open, and one note alone MUST look as it did without tabs. A tab MUST be able to be closed, reopened, moved and chosen without a mouse. A renamed or moved note MUST keep its tab. When the note in front is moved to the trash, a neighbouring tab MUST take its place, as when the tab is closed. Which tabs are open MUST be remembered on this device for each folder and MUST NOT be written to the vault.

- **Done when:** `noteTabs.test.tsx` passes.
- **Approval:** approved
- **Basis:** INV-SYNC-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#note-tabs)

#### REQ-WRK-52: A theme can be chosen in the app

A person MUST be able to choose any of the vault's themes that loads, and to give the choice back, without editing a file. The choice MUST be this device's, kept outside the vault. While the layout in use names a theme (`REQ-WRK-46`), choosing a theme MUST change the theme that layout names, and MUST leave the choice kept for other layouts as it was.

- **Done when:** `themeChoice.test.ts`, `the_themes_that_load_are_listed_by_name` and `choosing_a_theme_keeps_it_through_renderer_writes_until_cleared` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-53: A side can be shown or hidden from a command

A command for the left, the right and the bottom MUST fold the dock on that side and open it again, and MUST say so when the layout has nothing there. It MUST change this device only, not the layout file.

- **Done when:** "shows and hides a side from a command, and says when there is none" in `Workspace.test.tsx` passes.
- **Approval:** approved
- **Basis:** INV-SYNC-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-54: A right click on a space offers its actions

A right click on the tabs, the buttons or the background of a space MUST offer to fill the window with it, to fold it, and, in a vault that can be written, to style it. While a panel of the layout is closed, the same menu and a command MUST offer to reopen it where the layout has it, without a change to the layout file. A right click on a text field, the editor, selected text, a link, a picture or anything with a menu of its own MUST be left to it. The editor's own menu beside a line MUST offer Paste and Select all with extracting the block.

- **Done when:** "remembers the strip on this device, and opens it when its name is chosen" and "offers it only once a panel is closed, by command and by right click, and draws the layout again" in `Workspace.test.tsx`, "brings a closed panel back when its name on the strip is chosen" in `DockArea.test.tsx` and "offers Paste and Select all, and pastes the clipboard at the caret" in `commands.test.ts` pass.
- **Approval:** approved
- **Basis:** INV-SYNC-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#layouts)

#### REQ-WRK-55: A theme can be edited in the app

A person MUST be able to make a theme, copy one, and change its colors, shapes, typefaces, gradients and shadows without editing a file, and to take a change back. A change MUST be saved only when the theme reader accepts the whole result, and MUST NOT be written over a file that differs from what the editor read. A save MUST keep what it did not change, and the order of the file's members. The app MUST write a theme file only on the person's action.

- **Done when:** `ThemeEditor.test.tsx`, `a_saved_theme_changes_only_what_was_edited`, `a_theme_save_is_refused_when_the_file_changed_or_a_value_is_wrong`, `a_new_theme_is_empty_or_a_copy_and_never_replaces_a_file` and `a_preview_draws_what_a_save_would` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#editing-a-theme)

#### REQ-WRK-56: A theme's color names work in CSS

In a theme's stylesheet and in `free-form.css`, a theme file's name for a color MUST set that color and MUST be readable with `var()`. Where a rule also names the page's own value, that MUST win.

- **Done when:** `a_theme_file_name_sets_and_reads_the_pages_value` and `each_theme_file_color_name_is_the_one_a_theme_sets` pass.
- **Approval:** approved
- **Detail:** [Free-form CSS](free-form-css.md#18-hooks-contract)

#### REQ-WRK-57: Light or dark and density are kept

A person's choice of light or dark, and of compact density, MUST be kept on this device for the next start, outside the vault. Choosing the appearance the system shows MUST follow the system again at the next start.

- **Done when:** `appearance.test.ts` passes.
- **Approval:** approved
- **Basis:** INV-SYNC-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#look)

#### REQ-WRK-58: A folder's layout and theme can be named in the app

A person MUST be able to make the layout in use the one the folder opens in, and the theme drawn the folder's theme, without editing a file. The app MUST write only on that action, MUST keep the other members of the file, and MUST NOT replace a file it cannot read.

- **Done when:** `a_folder_names_its_layout_and_theme_and_keeps_what_else_the_file_holds`, `a_folder_default_is_refused_for_what_is_not_there_and_leaves_a_broken_file` and "offers what is in use, writes it, and offers nothing in a read-only folder" in `themeChoice.test.ts` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#a-layout-as-a-whole-design)

#### REQ-WRK-59: Looks are app data of their own

The looks of notes and spaces MUST be kept in `.notes-app/looks.json`, apart from custom CSS, and MUST apply whether or not custom CSS is on. A look MUST set only properties that change how something looks and cannot hide it, each within bounds, and MAY have colors of its own for dark. A value that cannot be used MUST be reported, left out, and kept in the file, and a file that cannot be read MUST NOT be written over. A look written as a block in `free-form.css` MUST be read from there until the first change to a look, which MUST move the blocks into `looks.json` after keeping a copy of the stylesheet.

- **Done when:** `a_look_is_kept_with_colors_for_dark_and_leaves_when_empty`, `a_change_keeps_what_the_file_holds_that_this_version_does_not_know`, `a_look_cannot_hide_what_it_is_on_or_name_an_address`, `blocks_are_read_until_the_first_change_moves_them`, `the_first_change_moves_the_blocks_and_keeps_a_copy_of_the_stylesheet`, and `a_broken_looks_file_is_left_as_it_is` pass, as does "works with the CSS file off, and offers to turn it on for a look written there" in `LookPanel.test.tsx`.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#where-looks-are-kept)

#### REQ-WRK-60: A note can hold named pages

A note MUST be able to hold pages that a person adds, names, reorders, and removes, and the editor MUST show one page at a time, chosen from a row of tabs, or the whole note. A page starts at a line holding only `<!-- page: Name -->`, outside any code block, list, quote, or comment, and the app MAY write that line into the note's Markdown. Text above the first page MUST show with every page. A page MUST NOT depend on a heading, and any heading MAY be used inside one. While one page shows, typing, pasting, and deleting MUST NOT change another page or a page line. Undo MUST show the page it changed. A link, a search hit, or the outline that points into another page MUST open it. Removing a page line MUST keep its text, and deleting a page with its text MUST be a separate, named choice.

- **Done when:** `a_page_line_counts_only_at_the_top_level_of_the_note`, `a_heading_section_ends_at_a_page_line`, `pages_are_added_at_the_end_or_before_a_line`, `pages_are_renamed_moved_joined_and_deleted`, `a_change_the_note_would_not_take_is_refused`, and `positions_are_counted_in_editor_units` pass, as do the tests in `pageView.test.ts`.
- **Approval:** approved
- **Basis:** INV-PORT-01, INV-PARSE-01, INV-CORE-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#pages-in-a-note)

#### REQ-WRK-61: A note can be listed in other folders

A person MUST be able to list a note in folders besides the one it lives in, and MUST be able to choose which of its pages each of those folders opens. Listing MUST NOT copy, move, or write the note's file or any other note. The list MUST be kept by the note's ID in the synced catalog and MUST follow a rename of the note, of a listed folder, and of a page. A listed row MUST open the note, and deleting it MUST only take the note out of that folder, never trash the file. A folder that is gone and a page name that is gone MUST be kept and reported where the list is edited. A person MUST be able to show every page from a note opened this way.

- **Done when:** `a_note_is_listed_in_other_folders_without_a_change_to_any_file`, `a_renamed_page_is_followed_and_a_removed_one_is_kept_on_the_list`, `a_folder_list_follows_a_renamed_note_and_a_renamed_folder`, `a_folder_list_is_kept_when_the_vault_is_reopened_and_its_folder_is_gone`, `a_folder_or_page_that_is_not_there_is_refused_and_records_nothing`, and `a_checkpoint_keeps_the_newest_record_of_each_note_and_folder` pass, as do the tests in `listed.test.tsx`.
- **Approval:** approved
- **Basis:** INV-PORT-01, INV-IDX-01, INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#a-note-in-several-folders)

#### REQ-WRK-62: The window is in four marked layers

The window MUST be drawn as a backdrop, a shell, panels and overlays, each marked with `data-layer` (`backdrop`, `shell`, `panel`, `overlay`). The backdrop MUST be behind everything, MUST hold nothing but the theme's background (`REQ-WRK-66`) and MUST never take a click. Nothing in a panel MUST be able to cover an overlay.

- **Done when:** `layers.test.tsx` passes, as does "carries the names the file gives each space and dock, and its layer" in `spaceDress.test.ts`.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Free-form CSS](free-form-css.md#18-hooks-contract)

#### REQ-WRK-63: A way back that your CSS cannot reach

While the vault's CSS is on the page, one keyboard shortcut MUST open a panel that turns it off. The panel MUST be in a closed shadow root that the page's selectors cannot reach, MUST be seen over any open dialog, and the shortcut MUST NOT be read from a keymap file. Note HTML MUST NOT carry the attributes the app's own styles find its parts by.

- **Done when:** `guard.test.ts` and `sanitizer_drops_the_names_the_app_styles_itself_by` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Free-form CSS](free-form-css.md#17-recovery)

#### REQ-WRK-64: A layout can name its spaces for your CSS

A space, a dock and a floating piece MUST be able to carry up to eight names of the person's choosing (`hooks` in the layout file), and MUST show them as `data-hook`. The Layout editor MUST let a person give and take away these names without opening the file. A name that cannot be used MUST be reported and left out, and the Layout editor MUST write none of what was typed while any of it cannot be used. The app MUST give no name a meaning of its own.

- **Done when:** `a_space_a_dock_and_a_floating_piece_carry_the_names_a_person_gives_them` and `a_space_is_given_names_and_has_them_taken_away` pass, as do "carries the names the file gives each space and dock, and its layer" in `spaceDress.test.ts` and "gives a space names for the person's own CSS, and takes them away" in `Arrange.test.tsx`.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Free-form CSS](free-form-css.md#18-hooks-contract)

#### REQ-WRK-65: The frame is named by data attributes

The window's frame (workbench, shell, docks, spaces and their panes, floating pieces and the status bar), the palette, the menus and the tooltip MUST name their parts by data attributes and MUST carry no class names of their own. A look that controls share, such as the one an icon takes, is not a name of a part. A dialog that takes the app's dialog look MUST say which it is with `data-dialog`.

- **Done when:** `frameNames.test.mjs` passes.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Free-form CSS](free-form-css.md#18-hooks-contract)

#### REQ-WRK-66: A theme can put your own picture or video behind the window

A theme MUST be able to name one picture or video of the person's own, kept in `.notes-app/backgrounds/`, and the app MUST draw it in the backdrop layer, a video muted and repeating. A person MUST be able to choose it, remove it and set how see-through the spaces are over it without editing a file. Choosing it MUST copy it into that folder and MUST NOT replace a file there. No background MUST come with the app or be written into a folder. It MUST hold still while the system asks for reduced motion and the motion guard is on (`REQ-WRK-37`), or while the person has paused it on this device, and a video MUST NOT play while the window is hidden. A file that is a link, a cloud placeholder or larger than 100 MiB MUST NOT be read. A background MUST NOT run code.

- **Done when:** `LiveBackdrop.test.tsx` passes, as do `a_background_is_copied_in_once_and_never_replaces_another`, `only_a_picture_or_a_video_in_the_backgrounds_folder_is_read`, `a_link_is_not_followed_out_of_the_vault` and `a_theme_names_a_background_file_and_how_much_shows`.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#live-background)

#### REQ-WRK-67: Layout, appearance, the status bar, relations and schemas are in one window

The app MUST offer one Settings window that holds the layout choice, the Layout editor and the layout file, this device's appearance and theme, where the status bar sits and what it shows, and the folder's relations (`REQ-ONT-41`) and schemas (`REQ-PRP-24`). It MUST open from the status bar, a key and a command. It MUST NOT keep settings of its own, and MUST NOT name a layout, theme or panel that no file declares.

- **Done when:** `Settings.test.tsx` and `statusSetting.test.tsx` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#settings)

#### REQ-WRK-68: Every feature has a place in the built-in layout

Each command MUST be reachable by pointing at something the built-in layout shows: a button, a menu, a panel, the status bar or Settings. Only a command that moves the keyboard's focus MAY be left out. The built-in layout MUST itself be a layout file, which the Layout editor can show, make and change in every part.

- **Done when:** `places.test.ts`, `the_default_layout_of_the_app_is_a_layout_file_like_any_other`, and "restores the fallback layout into real Dockview and reads it back" pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#the-built-in-layout)

#### REQ-WRK-69: Pieces are picked from a gallery, by one standard name each

The Layout editor MUST offer the pieces a layout can hold as a gallery: a small drawing over a name, in groups, with a search. It MUST show a few first and the rest on request. Each kind the app supplies MUST have one name, one word, such as `ButtonGroup`, used for it everywhere in the Layout editor. A piece MUST be added by a press and by dragging it to its place. The saved views of the folder MUST be in the gallery by their own names. The names MUST NOT change what a layout file says: the `kind` of each panel and the word on its tab stay.

- **Done when:** "finds a piece by its name, its group and the word on its tab", "puts a piece from the gallery where it is dropped", "fills a space from the gallery, with a saved view beside a built-in piece" and "lays a new piece over the window, and gives it a frame" in `Arrange.test.tsx` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#pieces)

#### REQ-WRK-70: Other looks can be tried with one press

The Layout editor MUST offer a few other arrangements of the window, each drawn small, and MUST show one on the window when it is chosen. Each MUST be made from the person's own layout, and the app MUST NOT ship a layout for it (`REQ-WRK-50`). Trying one after another MUST leave the layout as if only the last had been chosen, and one press MUST go back to their own.

- **Done when:** "tries a look and goes back, and remembers none of it" in `Arrange.test.tsx` and "turns a layout the other way round and back, and keeps only some of its spaces" in `arrangeTree.test.ts` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#looks)

#### REQ-WRK-71: A piece can move, from parts that combine

A `heading`, `text`, `label`, `picture`, `line` or `ornament` panel MAY say how it moves: what moves one after another, when, and what is then different from the way it rests. The app MUST offer these as parts that combine, and a few named starting points made of the same parts. It MUST NOT ship finished effects that cannot be taken apart.

- Everything that moves MUST be at rest while the system asks for less motion and the motion guard is on (`REQ-WRK-37`), with its words readable.
- Nothing in a note, and nothing that is typed in, moves.
- A text that is split MUST be given to a screen reader whole, and once.
- Nothing may run while no piece has anything to do, or while none is on screen.
- A motion that cannot be used MUST be reported, and its piece MUST show without it. The file keeps what it says.

- **Done when:** `a_piece_says_how_it_moves_and_a_motion_that_cannot_be_used_is_reported`, `timing.test.ts`, `drawn.test.ts`, `Moving.test.tsx` and `MotionPanel.test.tsx` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#motion)

#### REQ-WRK-72: What moves can stand on a path, and repeat

A piece that moves MAY stand on a path as large as the piece: a row, a column, a circle, an arch, a wave or a box. It MAY be there more than once. Its parts MUST stand on the path in their order, and a step MUST be able to take them along it. What goes past the end MUST come back at the start, and along a row or a column only once it is out of sight.

- **Done when:** `path.test.ts`, "stands on a path, spaces and copies too" in `Moving.test.tsx` and "puts a piece on a path, and it goes round at once" in `MotionPanel.test.tsx` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#motion)

#### REQ-WRK-73: Small pieces show one thing, and combine

A layout MAY hold pieces smaller than a list or a note: a `label` that tells one thing the app knows, one `property` of the open note, the `path` of the open note, the search box alone, an empty `surface`, and `buttons` drawn as one filled button, as toggles, as switches, as links to notes or as a bar. Each MUST work in any space and beside any other piece.

- A property piece MUST be edited in the same way, and be saved and undone in the same way, as in the list of them all. What a type declares for the property MUST come before what the piece says of it.
- The app MUST NOT name a property, a value or a note of its own in one.
- A switch and a toggle MUST say to a screen reader whether they are on, and a command with nothing to be on or off MUST stay a plain button.
- A piece with nothing chosen yet MUST say what to choose, and where.
- A file written before these forms existed MUST read as it did.

- **Done when:** `small_pieces_are_read_and_a_form_of_another_kind_is_reported`, `layouts_schema_accepts_unbound_builtin_panels_and_rejects_dead_bindings`, `SmallPieces.test.tsx`, "is a switch for what a command turns on and off, and a link to a note" in `ButtonsPanel.test.tsx` and "adds the small pieces, and turns one into another of its kind" in `Arrange.test.tsx` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#small-pieces)

#### REQ-WRK-74: Drawing makes pieces and grids, and shows what it will make

Drawing in the Layout editor (`REQ-WRK-26`) MUST make a piece over the window as well as a space in it, and equal parts and a grid as well as one line.

- While the hand is down, the window MUST show what the stroke would make, and where it makes nothing it MUST say so on the spot. Escape MUST leave everything as it was.
- A small box MUST offer the pieces closest to it in shape, and the piece chosen MUST take the box's place and size. The person MUST be able to put it in the window instead, and a larger box over the window.
- After a line, equal parts and a grid MUST be one press away, and the next line MUST NOT need one.
- Halves, thirds, quarters, line-ups and equal gaps MUST show when the hand is close to one, and nothing MUST snap unless Shift is held.
- Each MUST also have a way that needs no drawing.

- **Done when:** `drawing.test.ts`, `guides.test.ts`, `matching.test.ts`, and "divides into equal parts or a grid after a line, and changes its mind" and "lays a piece over the window where a small box is drawn, and puts it in the window instead" in `Arrange.test.tsx` pass.
- **Approval:** provisional
- **Basis:** INV-OPEN-01
- **Detail:** [Workbench and styling](spec/workbench-and-styling.md#drawing)

### EXT: Extensions and CLI

#### REQ-EXT-01: Extensions run in a sandbox with limits

Every extension call MUST run in a fresh store under limits of 32 MiB memory, 5M fuel, a 250 ms watchdog, and 1 MiB payloads.

- **Done when:** `runtime_invocation_uses_abi_v1_and_a_fresh_store_for_each_call`, `runtime_drops_stores_after_fuel_memory_and_timeout_traps`, `runtime_limits_payload_and_result_sizes_and_stubs_host_requests`, `runtime_catalog_cases_report_their_expected_diagnostics` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#extensions)

#### REQ-EXT-02: Extensions are enabled per device, by consent

An extension MUST stay off until the person on this device agrees to what it may do.

- **Done when:** `extensions.test.ts` passes.
- **Approval:** approved
- **Basis:** INV-SYNC-01
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#extensions)

#### REQ-EXT-03: Extension writes are confirmed

Command, importer, and exporter results MUST pass the same gate, apply only after confirmation, and write nowhere the person did not pick.

- **Done when:** `command_results_register_under_the_extension_id_and_apply_only_after_confirmation`, `importers_and_exporters_run_through_the_same_gate`, `exporter_results_write_only_to_the_user_picked_folder_outside_the_vault` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#extensions)

#### REQ-EXT-04: Ontology host calls only read

`ontology.get_schemes`, `ontology.get_predicates`, and `graph.traverse` MUST be read-only, need `read_index`, and accept no SQL or formula text.

- **Done when:** `ontology_operations_need_read_index_and_answer_from_the_session` passes.
- **Approval:** provisional
- **Basis:** INV-CORE-01
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#host-operations)

#### REQ-EXT-05: Instance pooling waits for a profile

The host MUST NOT use a large pooling allocator until profiling shows it is worth it.

- **Done when:** `a_thousand_calls_record_memory_and_cpu` measures 1,000 calls and the topic spec records memory and CPU.
- **Approval:** approved
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#extensions)

#### REQ-EXT-06: CLI exit codes mean one thing

The `notes` CLI MUST exit `0` on success, `1` on failure, and `2` only for a conflict.

- **Done when:** `runtime_invalid_input_exits_1_not_conflict_code_2`, `patch_requires_replace_confirmation_and_stale_revisions_exit_two` pass.
- **Approval:** approved
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#the-notes-cli)

#### REQ-EXT-07: The CLI will not write over a draft

`notes patch` MUST refuse a note with an unsaved draft, and MUST refuse when it cannot read the draft store.

- **Done when:** `patch_refuses_a_saved_draft_without_changing_the_note_or_draft_store`, `patch_fails_closed_on_an_unreadable_draft_database` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#the-notes-cli)

#### REQ-EXT-08: Racing patches give one winner

Concurrent patches from one revision MUST give one save and one conflict, without a lock file.

- **Done when:** `racing_patch_commands_with_one_revision_produce_one_save_and_one_conflict` passes.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#the-notes-cli)

#### REQ-EXT-09: Migrations are reviewed and run once

A migration MUST apply only the reviewed plan and record its spec hash and outcome, so it runs once across devices.

- **Done when:** `migrations_from_the_app_apply_only_the_reviewed_plan`, `concurrent_apply_processes_record_one_migration_result`, `a_value_changed_on_one_device_and_cleared_on_another_is_reported_by_every_step` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#migrations)

#### REQ-EXT-10: Context slices are repeatable

`notes context` MUST give byte-identical output for the same inputs, never cut inside a block, and accept a lens.

- **Done when:** `concurrent_context_compiles_return_identical_bytes`, `context_max_chars_cuts_between_blocks_and_reports_left_out_counts`, `a_context_lens_adds_inferred_edges_only_when_asked_and_respects_its_hop_limit` pass.
- **Approval:** approved
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#context-slices)

#### REQ-EXT-11: Graph export is lossy and offline

Graph export MUST be optional and never fetch anything. The `csv-edges`, Turtle and JSON-LD formats cover note-to-note edges only; `trig-1.1` is `REQ-ONT-39`. Turtle and JSON-LD MUST name notes and relations as `trig-1.1` does.

- **Done when:** `turtle_round_trips_every_edge_including_awkward_paths`, `a_context_url_is_refused_and_never_fetched`, `csv_edges_lists_stored_edges_and_adds_inferred_ones_on_request`, `turtle_and_json_ld_carry_the_same_edges` pass.
- **Approval:** provisional
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#graph-export)

#### REQ-EXT-12: SKOS checks never constrain a vault

SKOS lint MUST run only when asked and MUST NOT change an exit code or refuse a write.

- **Done when:** `the_skos_lint_is_opt_in_and_never_changes_the_exit_code` passes.
- **Approval:** provisional
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#graph-export)

#### REQ-EXT-13: Newer Semantic Web drafts wait

RDF 1.2, JSON-LD 1.3, and SHACL 1.2 Rules MAY be supported once they are final and in mainstream libraries.

- **Done when:** Not defined yet.
- **Approval:** deferred
- **Detail:** [Extensions and cli](spec/extensions-and-cli.md#graph-export)

### COL: Canvas and collaboration

#### REQ-COL-01: The canvas works without a GPU

The canvas MUST work with Canvas2D and the DOM; WebGPU is an optional enhancement.

- **Done when:** The test "draws edges and minimap nodes with Canvas2D when WebGPU is unavailable" passes.
- **Approval:** approved
- **Basis:** INV-PROG-01
- **Detail:** [Canvas and collaboration](spec/canvas-and-collaboration.md#the-canvas)

#### REQ-COL-02: Only the focused card edits

A canvas card MUST mount an editor only while focused.

- **Done when:** The test "mounts a live editor only while focused and restores its selection after blur" passes.
- **Approval:** approved
- **Detail:** [Canvas and collaboration](spec/canvas-and-collaboration.md#the-canvas)

#### REQ-COL-03: Moving cards changes only positions

Moving a card MUST save only coordinates and keep the rest of the view file.

- **Done when:** `canvas_moves_save_coordinates_and_keep_the_rest_of_the_view` passes.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Canvas and collaboration](spec/canvas-and-collaboration.md#the-canvas)

#### REQ-COL-04: Canvas files go in and out safely

Importing a JSON Canvas file MUST create a new view, and exporting MUST NOT replace a file.

- **Done when:** `obsidian_canvas_imports_as_a_new_view_and_exports_without_replacing_a_file` passes.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Canvas and collaboration](spec/canvas-and-collaboration.md#the-canvas)

#### REQ-COL-05: Collaboration is opt-in

Co-editing MUST stay off until the synced `.notes-app/collab.json` shares the vault or a folder.

- **Done when:** `yrs_binding_refuses_malformed_updates_and_does_not_activate_by_default`, `collaboration_paths_name_the_shared_note_or_the_opt_in` pass.
- **Approval:** approved
- **Detail:** [Canvas and collaboration](spec/canvas-and-collaboration.md#collaboration)

#### REQ-COL-06: One device writes the file at a time

Only the holder of the lease MUST write a shared note's Markdown.

- **Done when:** `lease_is_held_until_it_expires`, `another_devices_live_lease_means_it_writes_and_release_hands_over` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Canvas and collaboration](spec/canvas-and-collaboration.md#collaboration)

#### REQ-COL-07: Peers converge and undo stays yours

Devices MUST converge on the same text, and undo MUST revert only this device's edits.

- **Done when:** `empty_sessions_converge_after_the_first_local_edit`, `devices_that_seed_the_same_text_at_once_do_not_duplicate_it`, `undo_reverts_only_this_devices_edits` pass.
- **Approval:** approved
- **Detail:** [Canvas and collaboration](spec/canvas-and-collaboration.md#collaboration)

#### REQ-COL-08: Different histories are never merged silently

Starting texts that differ MUST NOT be merged without the person.

- **Done when:** `different_starting_texts_are_never_merged` passes.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Canvas and collaboration](spec/canvas-and-collaboration.md#collaboration)

#### REQ-COL-09: Retries back off

A transient sync failure MUST retry after 250 ms, doubling to 30 s with 20% jitter, reset on progress, and offer "Retry sync".

- **Done when:** `backoff_follows_d118`, `the_collaboration_backoff_matches_the_contract` pass.
- **Approval:** approved
- **Detail:** [Canvas and collaboration](spec/canvas-and-collaboration.md#collaboration)

#### REQ-COL-10: A canvas is read and written on screen

Dragging the background MUST scroll the canvas, a text card's text MUST be editable in place, and the arrows a canvas file holds MUST be drawn between their cards. A text card MUST be titled by its first line. A relation prompt MUST name both cards. The lines between one pair of cards MUST show one label with every relation's name. The minimap MUST NOT cover more than a third of the canvas's width or height, and a canvas too small for that has none.

- **Done when:** `a_text_card_takes_new_text_and_keeps_the_rest_of_the_view` and the tests "saves a text card's new text when the box loses focus", "scrolls the viewport until the button is let go" and "joins two cards by their IDs, with the arrowheads it asks for", "draws no minimap over a small canvas", "writes one joined label for both directions of a pair", "asks for a predicate when the view declares multiple connect choices", "titles a text card by its first line, never its ID" pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Canvas and collaboration](spec/canvas-and-collaboration.md#the-canvas)

### LIB: Encyclopedia Library

#### REQ-LIB-01: Reference works are never changed

The library MUST treat sources as read-only, and removing a work MUST leave its source and every note untouched.

- **Done when:** `citations_round_trip_and_show_unresolved_once_the_work_is_removed` passes.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Encyclopedia library](encyclopedia-library.md#3-principles)

#### REQ-LIB-02: The library lives outside the vault

Library databases MUST be per-user app data, never in the vault, and rebuildable from the sources.

- **Done when:** `citations_round_trip_and_show_unresolved_once_the_work_is_removed`, `changed_sources_are_indexed_again_and_versions_rebuild` pass.
- **Approval:** approved
- **Basis:** INV-IDX-01
- **Detail:** [Encyclopedia library](encyclopedia-library.md#6-indexing)

#### REQ-LIB-03: Search works while indexing

Titles MUST be searchable before later passes finish, and an interrupted index MUST resume.

- **Done when:** `titles_are_searchable_before_the_later_passes_finish`, `an_interrupted_index_resumes_where_it_stopped` pass.
- **Approval:** approved
- **Detail:** [Encyclopedia library](encyclopedia-library.md#6-indexing)

#### REQ-LIB-04: Reference content is untrusted

Archives and HTML MUST be limited, path-checked, and sanitized, and shown without scripts or network access.

- **Done when:** `hostile_archives_are_refused_or_neutralized`, `hostile_markup_is_neutralized` pass.
- **Approval:** approved
- **Basis:** INV-SAFE-01
- **Detail:** [Encyclopedia library](encyclopedia-library.md#10-security-and-licensing)

#### REQ-LIB-05: Citations are plain links

A citation MUST be a standard Markdown `ref:` link with a readable label, and MUST show unresolved rather than change when its work is gone.

- **Done when:** `citations_are_ordinary_markdown_links`, `citations_round_trip_through_their_link` pass.
- **Approval:** approved
- **Basis:** INV-PORT-01
- **Detail:** [Encyclopedia library](encyclopedia-library.md#8-integration-with-the-vault)

#### REQ-LIB-06: Reference links do not count as backlinks

`ref:` links MUST NOT count toward `backlink_count` or `in_degree_distinct`.

- **Done when:** `a_reference_link_counts_as_neither_a_backlink_nor_a_relation_degree` passes.
- **Approval:** approved
- **Detail:** [Encyclopedia library](encyclopedia-library.md#8-integration-with-the-vault)

#### REQ-LIB-07: Excerpts are asked for and credited

An excerpt MUST be inserted only on request, as a quote with attribution and the work's license.

- **Done when:** `excerpts_quote_and_credit` passes.
- **Approval:** approved
- **Detail:** [Encyclopedia library](encyclopedia-library.md#8-integration-with-the-vault)

#### REQ-LIB-08: Suggestions never block typing

Suggestions MUST run off the UI thread and discard answers for an older context.

- **Done when:** The test "drops an answer that a newer question overtook" passes.
- **Approval:** approved
- **Detail:** [Encyclopedia library](encyclopedia-library.md#7-finding-relevant-articles)

#### REQ-LIB-09: Reference links have their own table

Citations SHOULD be indexed apart from note links, so a vault can list the notes that cite a work.

- **Done when:** `notes_citing_a_work_are_listed_apart_from_note_links` lists the notes citing one work and shows a citation adds no note link, `a_library_link_is_a_citation_in_any_case_and_with_a_bare_percent` passes, and the reader lists them under an article (`app/src/features/library/library.test.tsx`).
- **Approval:** approved
- **Detail:** [Encyclopedia library](encyclopedia-library.md#8-integration-with-the-vault)

#### REQ-LIB-10: Semantic matching is opt-in and local

Semantic matching MAY be added, off by default and run only on the device.

- **Done when:** Not defined yet.
- **Approval:** deferred
- **Detail:** [Encyclopedia library](encyclopedia-library.md#7-finding-relevant-articles)

#### REQ-LIB-11: ZIM works are read in place

The library MUST read a ZIM file without extracting or changing it, within its limits, and MUST refuse what it does not support with the reason.

- **Done when:** `a_zim_work_is_read_in_place`, `corrupt_bytes_are_errors_never_panics` and `a_missing_zim_is_unavailable_and_keeps_its_index` pass, and two downloaded ZIM files match `zimdump` in article count and a sample of articles.
- **Approval:** approved
- **Detail:** [Encyclopedia library](encyclopedia-library.md#5-sources-and-import)

#### REQ-LIB-12: A PDF converts to a ZIM work

The app MUST convert the text of a picked PDF into a new ZIM file beside it, one article per page, with each figure on a page kept as a picture in its place, without changing the PDF or overwriting a file, and MUST refuse a PDF with no text.

- **Done when:** `each_page_becomes_an_article_the_reader_opens`, `a_drawing_becomes_a_picture_in_its_place_with_its_labels_as_the_alternative_text`, `an_existing_file_is_never_overwritten` and `what_cannot_be_converted_is_refused_and_nothing_is_written` pass, and a converted file opens in Kiwix.
- **Approval:** approved
- **Detail:** [Encyclopedia library](encyclopedia-library.md#5-sources-and-import)

### Shared reference

Material that belongs to no single topic.

#### Code architecture

The codebase is a **modular monolith in Rust with a micro-kernel-inspired core**. It compiles into one binary shared by the desktop app and the `notes` CLI. Modular code does not mean separate products.

The core handles only **notes**: files, blocks, links, properties, sessions, patches, and the catalog. Ontological capabilities plug into the existing index, autocomplete, inspector, and view pipelines. They stay quiet in a plain Markdown vault and activate as soon as declarations exist.

```text
+-------------------------------------------------------------------------+
|                       Presentation / Shell Layer                        |
|   SolidJS + CodeMirror 6  |   notes CLI   |  WASM Extensions (Wasmtime) |
|   (Unified notes UI)      |   (Direct)    |  (ABI v1, fresh Store)      |
+------------------------------------+------------------------------------+
                                     |  Typed Request / Response Boundary
                                     |  (No raw SQL, no UI formula text)
+------------------------------------v------------------------------------+
|                     Rust Core Micro-Kernel (Minimal)                    |
|  - SourceOffsetMap (UTF-8 <-> UTF-16, LF/CRLF/CR, BOM)                  |
|  - Revision & Concurrency (advisory locks as best-effort + rev check)   |
|  - Comrak AST Authority & Identity Projection (catalog <-> SQLite)      |
|  - Command / Event Dispatcher & Capability Gate                         |
+------------------------------------+------------------------------------+
                                     |  Acyclic Internal Crate APIs
+------------------------------------v------------------------------------+
|          Plug-In Subsystem Crates (Hook into Same Pipelines)            |
|  - Catalog & Checkpoints     - Schema, Facet & Label Enrichment         |
|  - Lossless Patcher          - Predicate Algebra & Inference Pipeline   |
|  - Indexer (Single Writer)   - Expression Evaluator & Query/Lens Engine |
|  - LiveDoc & Session Manager - Transfer, Migrations & Interop Export    |
|                              - Yrs Collaboration Engine (opt-in W7)     |
+------------------------------------+------------------------------------+
                                     |
        +----------------------------+----------------------------+
        |                                                         |
+-------v--------------------+                       +------------v-----------+
|   Vault Filesystem (Sync)  |                       |  Per-User App Data     |
|  - *.md (portable truth)   |                       |  - index.sqlite (WAL)  |
|  - .notes-app/* (configs)  |                       |  - drafts.sqlite (FULL)|
|                            |                       |  - library/ (W8)       |
|                            |                       |  - vocab/ (packs)      |
+----------------------------+                       +------------------------+
```

- **Notes-first micro-kernel.** The kernel hardcodes no note types, disciplines, predicates, views, or panels. Delete every declared file in `.notes-app/` and what remains is still a complete, fast, portable Markdown notes app.
- **Single-writer, multi-reader SQLite.** Writes go through one writer thread that maintains transactional `cache_` tables. Reads use a separate read-only connection. Saves never wait on indexing.
- **Sandboxed extensions.** Third-party code runs outside the kernel in a fresh Wasmtime `Store` per call, with bounded memory, fuel, and wall-clock time. Limits are conservative so pooling does not inflate idle RSS.

##### Dependency baseline

| Dependency | Target | Notes |
| --- | --- | --- |
| `rusqlite` / `libsqlite3-sys` | `0.44.0` / `0.41.0` | Bundles SQLite `3.55.0`. `rusqlite 0.44.0` hits an `auto_extension` compile error when combined with `libsqlite3-sys`'s `loadable_extension` feature. |
| SQLCipher | `4.22.0` | Only if ever enabled. |
| Comrak | `1.2+`/`1.3+` | Add `ammonia` and a CSP if raw HTML is permitted, because `tagfilter` was removed in `0.56.0`. |
| `@codemirror/view` | `>= 6.28.5` | Fixes the Chrome `EditContext` leak on `destroy()`. |

#### Shipped defaults

These values live in `docs/contracts/defaults.toml`.

| Setting | Default | Override or location |
| --- | --- | --- |
| SQLite version rule | `>= 3.54.1` (target `3.55.0`; `3.52.x` and `3.54.0` refused) | Hard startup and CI assertion |
| Index and drafts location | OS local, non-roaming app-data directory (`drafts`: `synchronous=FULL`) | `sync.json` chosen folder |
| Catalog layout in sync folders | `1 file per event` (segments of `500` / `1 MiB` only outside sync folders, post-spike) | Internal and `storage-and-sync.md` |
| Catalog checkpoint threshold | `1,000` events or `16 MiB` | Internal |
| `block_ancestry` recursion guard | `128` ancestors at most; parent cycles are refused when written | `docs/contracts/schema.sql` |
| Transitive `max_depth` | `12` | `.notes-app/predicates.json` |
| Predicate `cycle_policy` | `warn` | `.notes-app/predicates.json` |
| Tree view `dir` / `depth` | `dir: "incoming"`, `depth: max_depth ?? 12` | Panel, view, or block |
| Expression limits | `4,096 B`, `128` AST nodes, depth `16`, `4` nested filters, `10,000` scan rows | Hard core limits |
| Inspector collapse | Collapse inherited `>5` | Built-in UI rule |
| Hover preview | View block max `20` rows | Built-in UI rule |
| `@codemirror/view` minimum | `>= 6.28.5` (`EditContext` leak fix) | `package.json` |
| `LiveDoc` sync debounce | `150 ms` idle | Tuned in Stage 4 spike |
| `--window-material` | `none` | Theme `tokens` map |
| `free-form.css` and extensions | `off` per device | Device-local state |
| `style_tag` pattern and cap | `^[a-z][a-z0-9-]{0,31}$`, max `8` tags/item | `.notes-app/rules/*.toml` |
| WASM sandbox caps | `32 MiB` memory, `5M` fuel, `250 ms` watchdog (`50 ms` epoch tick), `1 MiB` payload/req/resp/res | Host runtime (manifest may lower) |
| WASM pooling | Disabled, or a small explicit cap, until profiled | Host runtime |
| Semantic Web export | Optional lossy RDF `1.1` / Turtle `1.1` and locally cached JSON-LD `1.1` (no remote `@context` fetch) | CLI `--format` |
| Collaboration retry backoff | `250 ms` base, `2x` factor, `30 s` cap, `+/-20%` jitter | Internal (`W7`) |

#### Workstream sequence and overview

There are eight main workstreams, `W1`–`W8`, plus `W1b`, `W2b`, and `W2c`.

##### Sequence

`Stage 0` → `Stage 1–2 (+ O1)` → `Stage 3 (+ O2) || W2a` → `Stage 4 (spike gate)` → `W1` → `W5 (+ O3)` → `W2b` → `W4` → `W3` → `W6` → `W7`

Parallel and deferred work:

- The `W1` reader, fallback, docks, palette, and keymap need only Stage 2 and W2a.
- `W1b` and `W2c` run beside the remaining workstreams once their prerequisites land.
- `W8` needs Stage 2, Stage 3, W1, and W2a. It does not require Stage 4.
- Defer `W7` Yrs co-editing and heavy Wasmtime pooling tuning until the core Markdown and ontology loop proves out in daily use.

##### Overview

| Workstream | Starts after | Delivers | Companion or notes |
| --- | --- | --- | --- |
| **W1** | Stage 2, W2a *(editor panels need Stage 4)* | Workbench: layouts, commands, keymap, Constructors | [WRK](#wrk-workbench-and-styling) |
| **W1b** | W1 | Layout maker, since replaced by the Layout editor (`REQ-WRK-26`) | `docs/free-form-css.md` §4, §8–§9 |
| **W2a** | Stage 0 | Base tokens, cascade layers, Live Preview height probe, theme loader, `@scope` / `[data-scope-id]` isolation | |
| **W2b** | W2a | Native window materials behind `--window-material` (`none`, `auto`, `vibrancy`, `mica`, `acrylic`) | Reduced transparency falls back to `none` |
| **W2c** | W2a, W1, W5 *(`data-style` needs W3)* | Free-form CSS file (`themes/free-form.css`, off per device) and style maker | `docs/free-form-css.md` §5–§9, §22–§23 |
| **W3** | Stage 3 expressions, W2a | Visual rules (`[[style]]`), `--rule-*` tokens, `style_tag` → `data-style` (max 8 tags/item) | — |
| **W4** | W1 registry, Stage 2 patches, Stage 3 queries | Wasmtime extension sandbox | [EXT](#ext-extensions-and-cli) |
| **W5** | Stage 2 patches, Stage 3 queries | `notes` CLI, migrations, context slices, Integrated Ontology O3 | [EXT](#ext-extensions-and-cli) |
| **W6** | Stage 4 sessions, W1, Stage 3 predicates | Spatial canvas: Canvas2D/DOM required, WebGPU optional, focus-only cards, `on_connect` write-back | — |
| **W7** | Stage 4 sessions, undo | Opt-in Yrs collaboration | [COL](#col-canvas-and-collaboration) |
| **W8** | Stage 2, Stage 3, W1, W2a | Encyclopedia Library | [LIB](#lib-encyclopedia-library) |

---

## Deferred work

The built parts stay. No new work goes in until the core is easy to use, and agents do not extend them.

- WebGPU canvas rendering
- RDF, Turtle, and JSON-LD export, and the SKOS check
- Vocabulary packs
- Window materials
- More lens filters, such as `schemes` and `as_of` (`qualifier_filter` and `max_inference_hops` are already built and stay)
- More collaboration work

Editing an existing type on screen is also left for later.

---

## Glossary

- **Assertion qualifier:** A property attached to one `relation_edges` assertion through a stable `assertion_key`, written as an inline span or an indented child bullet.
- **Empty slot:** An unasserted `required` or `x-notes.prompt: true` field shown in the `record` inspector without writing placeholder text.
- **Epistemic lens:** An optional filter on views, view blocks, and `notes context` that narrows results by qualifier, inferred edges, or inference depth. Its `schemes` and `as_of` fields are named but not built.
- **Orphan review:** A review row in the `diagnostics` panel for a block or note identity whose text vanished, offering Confirm or Dismiss.
- **`record` panel:** The built-in property inspector, which follows the active note or block and shows schema-driven typed controls.
- **Shape:** A cross-field schema constraint (`exactly_one_of`, `mutually_exclusive`, `requires_if`, `disjoint_with`) that raises non-blocking diagnostics.
- **`style_tag`:** A pattern-checked tag that `[[style]]` rules put into `data-style` (at most 8 per item) for `free-form.css` to select.
- **Transition:** A schema state-machine edge with an optional `guard` and `require_input`, batched within one store.
- **View block:** A fenced `view` code block in Markdown holding a saved view ID or an inline JSON view.
- **Vocabulary pack:** A read-only external ontology package in `<app-data>/vocab/<pack_id>/`, shown in `[[` completion.
- **Window material:** Opt-in native shell vibrancy, Mica, or acrylic, chosen with `--window-material`.
- **Write-back:** A view interaction (`on_drop`, `on_connect`) sent through the revision-checked patch path.
