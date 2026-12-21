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

The move into this shape is not finished. Older text that has not yet become requirements is kept under its topic, marked **Text still to move**, and it still applies. The [plan](superpowers/plans/2026-12-21-goober-vault-plan.md) says when each part moves.

## Contents

- [The idea](#the-idea)
- [How to read a requirement](#how-to-read-a-requirement)
- [Invariants](#invariants)
- [Build order](#build-order)
- [Release gates](#release-gates)
- [Topics](#topics)
- [Deferred work](#deferred-work)
- [Glossary](#glossary)
- [Appendix: live-index rekey status](#appendix-live-index-rekey-status)
- [Appendix: SQLite reference schema](#appendix-sqlite-reference-schema)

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
| [`docs/adr/`](adr/) | Why a choice was made | Current behavior |
| [`docs/status.md`](status.md) | What is built, for each ID | Requirements |
| [`docs/archive/legacy-id-map.md`](archive/legacy-id-map.md) | Where each legacy `D#` went | Anything else |

If two files disagree, contracts win on exact values, and this rulebook wins on everything else. The disagreement itself is a bug to report.

Other documents: fixture catalogs in `fixtures/` (executable Given/When/Then proof), spikes in `docs/spikes/` (results for one OS and provider), and the companion guides `docs/how-the-app-works.md`, `docs/build-playbook.md`, `docs/free-form-css.md` and `docs/encyclopedia-library.md`.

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
- **INV-ANCHOR-01: No ordinal-based durable keys.** Catalog qualifiers and external references never attach to hashes derived from bare sibling ordinals (`src|pred|tgt|ordinal`). Those keys break when an item is inserted above a relation.

### Sync

- **INV-SYNC-01: Synced and device-local data stay separate.**
  - *Synced:* vault `.md` files and `.notes-app/`.
  - *Device-local:* `index.sqlite`, `drafts.sqlite`, `device.json`, `sync.json`, journals, `contexts-cache/`, `library/`, `vocab/`, `extensions-enabled.json`, `dismissed-reviews.json`, and `workspace-state.json`.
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
   | Layout maker and layout editor | Layout maker, with its "Edit as JSON" button |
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

### Verification by subsystem

#### Storage, SQLite, and sync

- Writes are serialized, and parallel parsing is deterministic.
- A `user_version` bump rebuilds atomically through a temp file, clears stale `-wal`/`-shm`, and leaves `drafts.sqlite` untouched.
- `PRAGMA foreign_keys = ON` is set on every connection.
- SQLite is `>= 3.54.1` (`3.55.0` target).
- Vault and remote paths are refused, and the read-only fallback stays live.
- A save made during a 10k-note index finishes before indexing ends.
- Eviction never deletes.
- Conflict copies are skipped or flagged without aborting open, and temp namespaces are ignored.

#### Identity, catalog, and retirement

- Block IDs survive edits, renames, and rebuilds.
- `|` is rejected from `file_id`/`block_id`.
- `block_aliases` flatten to 1 hop on `alias.add`.
- A truncated segment halts cleanly (`sync incomplete`).
- A deleted and recreated note keeps its old app values orphaned.
- A block app value mints an ID.
- Orphan reviews survive a restart.
- An interrupted rename converges identically at open and in session.
- Undoing a first write emits `remove`.
- The full retirement, pruning, and returning-device suite passes per `docs/spec/device-retirement.md`.

#### Offsets, patching, and moves

- `SourceOffsetMap` round-trips LF, CRLF, lone CR, mixed endings, emoji, and BOM.
- Comrak dialect fixtures pass: table `sourcepos`, same-line `$$...$$`, and frontmatter wikilink lists.
- A no-op patch is byte-identical.
- The messy YAML corpus runs against `yamlpath`+`yamlpatch` and `oneyaml`.
- A stale revision is rejected with 0 writes.
- A property added before `^id` keeps the anchor last.
- `Make portable` is deterministic.
- Block move and `extract_to_note` recover from a crash, with Finish/Dismiss.

#### Properties, schemas, and ontology

*Properties and conflicts*

- Frontmatter, line, span, and child qualifiers have exact byte spans.
- A property attaches to its heading with 0 or 1 blank line between them.
- Duplicate, storage, malformed, and type conflicts are surfaced honestly.
- `!unset` stops the walk.
- `merge` modes match the Section 9 oracles.
- Schema `formula` precedence and short-circuiting hold.

*Qualifiers and keys*

- The `assertion_qualifiers` `CHECK` rejects a non-null `edge_id` on `catalog`/`pack`.
- `catalog` qualifiers survive edge delete and re-insert.
- The Rust `assertion_key` stays stable when a reorder shifts ordinals.

*Ontology*

- `note`/`block` facets compose at scope level.
- Homonym labels appear in `[[` completion.
- Redirects are cycle-guarded on insert and update.
- `sub_property_of`, `property_chain`, `disjoint_with`, and `cycle_policy` are covered.
- `cache_inferred_edges` is deduplicated and matches `oracle_inferred_edges`.

#### Queries, lenses, and views

- SQL is rejected, and byte, AST, depth, and 10k-row limits are enforced.
- The UI sends no formula text, and view blocks use the core ordinal.
- JS IPC preserves `value_int` above `2^53`.
- An app-value write emits `query.delta` in the same tick.
- Caches match their oracles.
- `in_degree_distinct`/`in_edge_count` exclude self-edges and virtual or inferred rows.
- `nearest()` skips seed defaults.
- `lens` filters schemes, qualifiers, inferred edges, and `as_of`.
- `[[` completion is field-scoped, and alias labels use the candidate's own key.

#### Editor, workbench, and styling

- The Stage 4 physical-device spike passes on each platform, including CJK IME.
- The `@codemirror/view >= 6.28.5` leak check passes, and `EditorView.atomicRanges` is used.
- Live mirrors converge.
- A WASM Comrak slice split is rejected, and the cycle guard stops recursion.
- `Cmd+Z` is unified across stores.
- Deleting all layouts and the keymap leaves the fallback app.
- Keymap `when` precedence and dual-matched `schema:` atoms work.
- Live Preview line height does not vary.
- `--window-material` fallbacks work.
- `style_tag` puts at most 8 valid tags in `data-style`.
- `free-form.css` and the makers pass `docs/free-form-css.md` §9 and §23.

#### Extensions, CLI, canvas, collaboration, and library

*Extensions*

- The Wasmtime `Store` drops cleanly across 1,000 calls, with bounded pool RSS and a CPU measurement.
- `fixtures/extensions/catalog.json` passes.
- Ontology host operations are read-only.

*CLI and export*

- CLI exit codes are `0`/`1`/`2`.
- `notes patch` refuses unsaved drafts.
- Concurrent `notes patch` runs leave 1 success and 1 exit `2`, with no lock file.
- `notes context` output is byte-identical, keeps units uncut, and supports `lens`.
- Optional RDF `1.1`/Turtle `1.1`/cached JSON-LD `1.1` export round-trips with zero HTTP fetches.

*Canvas, collaboration, and library*

- Canvas editing is focus-only.
- Yrs convergence and backoff work.
- W8 passes `docs/encyclopedia-library.md` §12.

---

## Topics

Add a requirement directly under its topic heading, above that topic's **Text still to move**.

| Code | Topic | Topic spec |
| --- | --- | --- |
| `STO` | Storage and sync | `docs/spec/storage-and-sync.md` |
| `IDN` | Identity and catalog | `docs/spec/identity-and-catalog.md` |
| `RET` | Device retirement | [`docs/spec/device-retirement.md`](spec/device-retirement.md) |
| `PAT` | Patching and moves | `docs/spec/patching-and-moves.md` |
| `PRP` | Properties and schemas | `docs/spec/properties-and-schemas.md` |
| `ONT` | Ontology and relations | `docs/spec/ontology-and-relations.md` |
| `VUE` | Queries and views | `docs/spec/queries-and-views.md` |
| `EDT` | Editor and inspector | `docs/spec/editor-and-inspector.md` |
| `WRK` | Workbench and styling | `docs/spec/workbench-and-styling.md` |
| `EXT` | Extensions and CLI | `docs/spec/extensions-and-cli.md` |
| `COL` | Canvas and collaboration | `docs/spec/canvas-and-collaboration.md` |
| `LIB` | Encyclopedia Library | [`docs/encyclopedia-library.md`](encyclopedia-library.md) |

A topic spec that does not exist yet is written when its topic moves. Until then, the [living spec](spec/README.md) files and the text below hold the detail.

### STO: Storage and sync

**Text still to move**

##### Stage 0: Baseline and storage safety

**Preserve the baseline.** Keep the single SQLite writer thread, parallel Comrak parsing, separate read-only index connection, and virtualized file tree.

**Harden the SQLite version and Cargo gate.**

- Target `rusqlite 0.44.0` / `libsqlite3-sys 0.41.0`, which bundles SQLite `3.55.0` (MSRV Rust `1.88`/`1.89`).
- Assert runtime `SELECT sqlite_version() >= 3.54.1` at startup and in CI. This floor closes:
  - The WAL-reset bug present since `3.7.0`.
  - The withdrawn `3.52.0` release.
  - `CVE-2026-11822` (`< 3.53.2`).
  - The Oct 30, 2026 CVE wave (`< 3.54.0`), including `CVE-2026-119375`/`RUSTSEC-2026-0459`.
  - The `3.54.0` 32-bit heap overflow.
- Note that `3.55.0` adds `SQLITE_LIMIT_CTES`.
- Audit lockfiles for `links = "sqlite3"` version blockers (`sqlx-sqlite 0.9.0`, `matrix-sdk-sqlite 0.19.1`, `sqlcipher-src`), and prevent silent transitive downgrades.
- Plan for manual table rebuilds. `ALTER TABLE` in `3.53.0+` adds and removes `NOT NULL` and `CHECK`, but column type changes, `UNIQUE`, and foreign keys still require a rebuild.

**Keep databases local.**

- Store `index.sqlite` (`synchronous = NORMAL`) and `drafts.sqlite` (`synchronous = FULL`) in the local, non-roaming app-data directory.
- Refuse paths inside vaults or on remote, UNC, or network drives. Never place `-wal` files on synced or remote mounts.
- Fall back to a live, in-memory, read-only vault when no local folder is writable.

**Treat advisory locks as best effort.** Revision checks remain the true write guard. OS `flock()`/`fcntl()`/`lockf()` locks are cooperative guards on local files only. They give no guarantee against:

- Non-cooperative external editors.
- BSD NFS no-ops.
- Byte-range emulation quirks on Linux NFS (`>= 2.6.12`) and SMB (`>= 5.5`).
- `fork()` ownership bugs and lock-upgrade races.
- NFSv3 NLM stale locks and NFSv4.x lease drops.
- `mmap` incompatibility.

##### Filesystem layout

```text
<vault>/
  *.md                                      portable notes & authored ^block-id anchors
  .notes-app/
    vault.json                              { "vault_id": "<id>" } — synced vault identity
    schemes/<scheme-id>.json                optional namespace, pack bindings & RDF 1.1/SKOS maps
    concepts/<scheme-id>.ndjson             optional non-file reference entries for [[ completion
    schemas/<schema-id>.schema.json         typed schemas (x-notes.{ontology, storage, ui})
    schemas/.versions/<hash>.json           immutable schema version blobs
    predicates.json                         relation algebra, qualifiers, promotion, cycle policies
    tasks.json                              declared task statuses (open | complete | excluded)
    catalog/<device-id>/<evt-or-seg>.ndjson 1 file/event in sync folders; segments only post-spike
    catalog/<device-id>/checkpoint-<clock-hash>.json
    materializations/                       W7 single-writer lease markers
    yrs/                                    W7 append-only Yrs CRDT update logs
    rules/*.toml                            [[derive]], [[derive_edge]], and [[style]] rules
    views/*.json                            saved views & canvas layouts (with optional lens)
    layouts/*.json                          declared panel trees & docks
    keymap.json                             key chords & `when` clauses
    migrations/*.json                       declared bulk refactors (W5)
    contexts/*.json                         deterministic context slice specs (W5)
    extensions/<id>/manifest.json           WASM extensions (ABI v1, W4)
    themes/*.tokens.json                    theme token definitions (W2a)
    themes/bindings.json                    active theme bindings (W2a)
    themes/free-form.css                    optional user stylesheet, off per device (W2c)

<per-user app data>/                        (local, non-roaming, never synced, never in vault)
  sync.json                                 sync roots, conflict-copy patterns, chosen data folder
  vaults.json                               vault_id -> last known path hints only
  contexts-cache/                           locally cached JSON-LD 1.1 @context files (no remote fetch)
  library/                                  W8 Encyclopedia Library & its indexes
  vocab/<pack_id>/                          read-only external vocabulary packs (MSC, MeSH, GO, WD, LCSH)
  vaults/<vault_id>/
    index.sqlite                            derived rebuildable index (WAL, synchronous=NORMAL)
    drafts.sqlite                           durable unsaved drafts (WAL, synchronous=FULL)
    device.json                             device_id, last_sequence, local_counter (+ counter lock)
    journal/                                block move, extraction, and rename journals
    extensions-enabled.json                 device-local enabled extension IDs
    dismissed-reviews.json                  dismissed orphan/relink reviews
    workspace-state.json                    active layout, tabs, geometry, zoom, col/sort overrides
```

### IDN: Identity and catalog

**Text still to move**

##### Stage 1: Identity, catalog, transfer, and cloud-sync resilience

**Vault identity.** Store it in `.notes-app/vault.json`. Show a `Back up and recreate` banner if the file is invalid or unwritable.

**Sync-safe catalog layout.**

- Emit **1 immutable file per event** inside any detected or declared sync folder.
- Keep segment rollover (`500` events / `1 MiB`) strictly off synced folders until a provider passes every scenario in `docs/spikes/catalog-sync.md`.
- Create checkpoints at `1,000` events / `16 MiB`, ordered by vector-clock dominance.

**Conflict copies and temp files.** On startup and watch:

- Never abort workspace open because of an unparseable or conflicted filename. Skip or quarantine unrecognized files with a warning.
- Ignore Syncthing temp namespaces (`.syncthing.*`, `~syncthing~`).
- Deduplicate re-ingested event IDs.
- Flag probable sibling conflict copies (`conflicted copy`, `.sync-conflict-*`, `ops-2.jsonl`) for manual review.
- Warn about multi-file metadata corruption across offline Syncthing devices.

**Dataless files and cloud eviction.**

- **APFS:** Check `SF_DATALESS` before reading. Set `IOPOL_MATERIALIZE_DATALESS_FILES_OFF` and handle `EDEADLK` cleanly. `stat`/`getattrlist` still materialize dataless parent directories.
- **Windows:** Check `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`.
- **OneDrive on macOS `12.3+`:** Expect APFS and Files On-Demand to be enforced under `~/Library/CloudStorage/...`.
- **All platforms:** Hydrate with bounded concurrency and visible progress instead of hanging. Flag suspicious 0-byte overwrites without silently wiping index history.

**Block and note identity.**

- Use position-independent block fingerprinting and internal `(device_id, local_counter)` IDs.
- Derive orphan and relink reviews in `diagnostics` (`dismissed-reviews.json`).

**Device retirement.** Retirement, cut-offs, checkpoint pruning, and returning-device reconciliation are specified only in `docs/spec/device-retirement.md`.

**Transfer.**

- **Import:** Read-only and BLAKE3-verified. It skips symlinks and never overwrites.
- **Export:** Plain Markdown, omitting `.notes-app/`.
- **Workspace backup:** BLAKE3-verified. It excludes all device-local files except an opt-in `drafts.sqlite` snapshot.

### RET: Device retirement

The rules are in [device-retirement.md](spec/device-retirement.md).

### PAT: Patching and moves

Offset and patching text is in Stage 2, under [PRP](#prp-properties-and-schemas).

### PRP: Properties and schemas

#### REQ-PRP-01: Add any property from the inspector

A person MUST be able to add a property of any name from the inspector and MUST choose its type; the app MUST NOT guess it. A name the note already uses in any letter case, or one holding `:`, `[`, `]`, or a line break, MUST be refused.

- **Done when:** `AddPropertyForm.test.tsx` and the "adding any property" tests in `PropertyInspector.test.tsx` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01

#### REQ-PRP-02: Make a type from a note

A person MUST be able to make a type from a note without editing JSON. Making one MUST NOT replace a file or reuse an existing type's ID, and the ID MUST match `^[a-z0-9][a-z0-9-]{0,63}$`. A read-only vault MUST NOT offer it.

- **Done when:** `a_defined_type_matches_the_note_it_came_from`, `defining_a_type_never_replaces_a_file`, `type_ids_are_safe_file_names` and `DefineTypeDialog.test.tsx` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01

**Text still to move**

##### Stage 2: Offsets, patching, metadata, and enrichment (O1)

**Comrak authority and hardening.**

- Align on Comrak `1.2+`/`1.3+` with `ofm_comments`, `ofm_callouts`, `ofm_block_ids`, `math_dollars_block`, and `grid_table`.
- Account for Comrak's non-incremental `typed_arena` + `RefCell` architecture, and for `try_parse_document` cancelling every 256 steps.
- Sanitize with `ammonia` and a CSP anywhere raw HTML is enabled (`tagfilter` was removed in `0.56.0`).
- Add regression fixtures for:
  - Autocompleted table cell `sourcepos`.
  - Same-line `$$...$$` math breaking downstream wikilinks.
  - Multiple frontmatter wikilinks requiring a YAML list type.

**Offsets.** `SourceOffsetMap` handles LF, CRLF, lone CR, mixed endings, and BOM. Files with invalid UTF-8 are read-only.

**Lossless YAML writer selection** (`docs/spikes/yaml-corpus.md`).

| Role | Candidates |
| --- | --- |
| Benchmark | **`yamlpath` + `yamlpatch` (`1.32.0`)** against **`oneyaml` (`1.2.0`)** |
| Baselines | `yaml-edit`, `noyalib`, and `yaml-rt-core` (`0.3.2`) |
| Excluded | Archived `serde_yaml` (`0.9.34+deprecated`), unmaintained `yaml-rust` (`RUSTSEC-2024-0320`), and deprecated `serde_yml` (`0.0.13` shim) |

The test corpus covers:

- Colons, leading zeros, and tabs.
- YAML 1.1 booleans (`yes`/`no`/`on`/`off`).
- Multi-document `---`/`...`.
- Custom tags (`!expr`).
- Anchors and aliases (`&`/`*`), with alias-expansion resource budgets.
- Non-string keys (`true: true`).
- Flow and block lists, and frontmatter wikilink lists.

**Patching and block moves.**

- Build a lossless, span-preserving Markdown/YAML patcher for `property.value`, `property.add`, `property.remove`, and `task.toggle`. It keeps `^id` last.
- Generate deterministic 8-character base32 `Make portable` anchors.
- Journal block moves in 6 steps, with Finish / Dismiss recovery that never deletes text.

**Properties and tasks.**

- Extract properties from `frontmatter`, `line`, `span`, and `catalog`.
- Distinguish the `!unset` sentinel from `remove`.
- Support `merge` modes `override`, `union`, `intersect`, `min`, and `max`.
- Map task statuses in `tasks.json`.

**Integrated Ontology O1.** Plug these directly into indexing, `[[` completion, and schema matching:

- Hardened `entities`, `schemes`, and `concept_labels`.
- `entity_redirects`, cycle-guarded on insert and update.
- `scope_schema_matches` (`applies_to: note | block | both`, `x-notes.{ontology,storage,ui}`).

**Inspector.** Ship the `record` panel in Stage 2's minimal, fixed 3-panel host. It supports direct and collapsed tiers, empty `required`/`prompt` slots, and array item controls.

### ONT: Ontology and relations

#### REQ-ONT-02: Saving a relation definition loses nothing

Saving a relation definition MUST change only that relation's answers in `.notes-app/predicates.json`, keeping other entries and unknown keys. A file that changed since it was read, or cannot be read, MUST be left as it is.

- **Done when:** `defining_a_relation_keeps_other_entries_and_unknown_keys`, `a_hand_edit_made_meanwhile_is_kept` and `an_unreadable_definition_file_is_left_alone` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01

#### REQ-ONT-03: Define a relation on screen

A person MUST be able to define a relation without editing JSON, from an inspector row whose value is a link or from the command "Define a relation". A read-only vault MUST NOT offer either.

- **Done when:** `DefineRelationDialog.test.tsx` and the "defining a relation" tests in `PropertyInspector.test.tsx` pass.
- **Approval:** approved
- **Basis:** INV-OPEN-01

**Text still to move**

##### Ontological capabilities

There is no separate ontology app and no forced form. Each tier builds on normal Markdown notes:

| Tier | What you write in a note | What the app shows automatically |
| --- | --- | --- |
| **1. Plain prose** | `[[Entropy]]` | Backlinks, hover preview, and a graph edge |
| **2. Typed or promoted edge** | `generalizes:: [[Clausius Entropy]]`, or a link under a `promote` heading | A typed `relation_edges` row, a `Tree`/`Graph` view edge, and a domain/range check |
| **3. Qualified edge** | `- isomorphic_to:: [[info:Shannon Entropy]]` with indented `  - conditions:: ...` and `  - source:: [..](ref:...)` | `assertion_qualifiers`, attached by a stable anchor/content `assertion_key` (never a bare ordinal) and shown inline in `record` and hover cards |
| **4. Facet-typed note or block** | Frontmatter or block properties matching one or more schemas (`applies_to: "note" \| "block" \| "both"`) | Compatible constraints composed in the `record` inspector; `x-notes.{ontology,storage,ui}` keeps the concerns separate |
| **5. Cross-discipline algebra and interop** | `sub_property_of`, `property_chain`, `disjoint_with`, `cycle_policy`, `schemes/*.json`, and `vocab/` packs | See below |

Tier 5 produces three results:

- Implied edges appear in normal views, with hover provenance traces (`derivation_json`).
- Homonym labels and external terms appear in `[[` completion.
- The CLI exports lossy `rdf-1.1`/`turtle-1.1`, locally cached `json-ld-1.1`, and `csv-edges`.

###### Dual-Authority Gate

This gate must pass before Phase O2 introduces catalog qualifiers.

- **Before the gate:** Ship Stages 0–2 with Markdown strictly authoritative for content, properties, and child-bullet qualifiers. Use `catalog` only for minted IDs and opt-in, schema-declared `storage: app` properties.
- **To pass the gate:** Rekey PR 1's `CHECK` constraints, edge-rebuild survival test, and anchor/content `assertion_key` reorder tests must pass and prove zero drift in live use. Only then widen `catalog`-backed qualifiers on `relation_edges`.

###### Integration rules

- **Notes remain first-class.** `entities` is a lightweight index lookup table. It bridges notes, blocks, optional non-file terms, external IRIs, and W8 `ref:` links so `[[` completion and graphs treat them alike. It does not turn every note into an abstract database record.
- **Metrics never drift.** Each metric has one definition:

  | Metric | Counts |
  | --- | --- |
  | `backlink_count` | Distinct other notes that link to or embed the target; no self-edges |
  | `in_degree_distinct` | Distinct `(predicate, source_file_id)` pairs from other notes on stored `relation_edges` |
  | `in_edge_count` | Stored non-self incoming edges, including multiplicity |

  Neither `in_degree_distinct` nor `in_edge_count` counts virtual inverse/symmetric or inferred rows.
- **Validation is open-world.** Some academic domains contain legitimate cycles, such as dualities and mutual definitions. `cycle_policy` defaults to `warn` and never blocks saves or indexing.
- **Filter bars are the lenses.** Saved views, fenced `view` blocks, and `context.compile` accept an optional `lens` in the normal view filter bar. Its fields are `schemes`, `qualifier_filter`, `include_inferred`, `max_inference_hops`, and `as_of`.

###### Semantic Web interop boundary

| Status | Scope |
| --- | --- |
| **Supported** (optional, explicitly lossy adapters) | **RDF 1.1 / Turtle 1.1**, and **JSON-LD 1.1** using **locally cached `@context`s only** |
| **Export lint only** | **SKOS** integrity rules (`S13`, `S14`, `S27`) and non-transitive `skos:broader`, as optional export diagnostics (`info`/`warning`) |
| **Deferred** until finalized and supported by mainstream libraries | **RDF 1.2** triple terms (`<<(...)>>` / `rdf:reifies`), **JSON-LD 1.2 / 1.3**, and **SHACL 1.2 Rules** |

- **No remote contexts:** Never fetch a JSON-LD `@context` over HTTP at runtime. Doing so can run orders of magnitude slower than plain JSON parsing, pull contexts of `1.5 MB+` such as `schema.org`, and add SSRF exposure.
- **No SKOS vault constraints:** SKOS rules clash with casual personal tagging, so they never constrain the vault.

### VUE: Queries and views

**Text still to move**

##### Stage 3: Queries, qualifiers, inference (O2), and views

**Expression evaluator.** Build a bounded Rust evaluator, with optional identical SQL pushdown. Limits are `4,096 B`, `128` AST nodes, depth `16`, `4` nested filters, and `10,000` scan rows per cell.

**Functions and derivation.**

- Provide `nearest()`, `diagnostic_count`, `task_progress`, `backlink_count`, and `in_degree_distinct` / `in_edge_count`.
- Support derivation rules (`[[derive]]`) and **derived edges (`[[derive_edge]]`)**.
- Apply schema `formula` precedence: `authored/app` > `derived` > `seed default`.

**Hardened Ontology O2** (after the [Dual-Authority Gate](#dual-authority-gate)).

- Attach `assertion_qualifiers` by an **anchor- or content-stable `assertion_key`**, never a bare sibling ordinal.
- Add predicate algebra: `sub_property_of`, `property_chain`, `asymmetric`, `irreflexive`, `disjoint_with`, and `cycle_policy`.
- Add deduplicated `cache_inferred_edges` with `derivation_json` traces, and `oracle_inferred_edges`.

**Strict oracle semantics.** Combining views must:

- Validate `json_valid()`/`json_type()='array'`.
- Distinguish values by `(jtype, canonical_json)`: `1`, `1.0`, `true`, `"1"`, `null`, and objects are all different.
- Rely on object key order canonicalized in Rust before indexing.
- Emit explicit conflict, malformed, and type statuses instead of hiding them behind `'valid'`.
- Reject mixed `number` and `date`/`datetime` values in `min`/`max` (`type_conflict`).
- Store exact integers above `2^53` in `value_int`, mutually exclusive with `value_num` on numbers and serialized safely across JS IPC.
- Normalize calendar dates in UTC.
- Break ties deterministically without `prop_id`.
- Preserve single-scope `origin`/`source_scope_id`.

**Materialized caches.** Verify `cache_block_ancestry`, `cache_effective_properties`, `cache_relation_closure`, `cache_promoted_edges`, and `note_fts` against the hardened Section 9 views or Rust oracles.

**Views.**

- Saved views: `table`, `list`, `board`, `tree`, and `graph`.
- In-memory views with intrinsic file fields (`name`, `path`, `modified`).
- Fenced `view` blocks, limited to 20 static rows in hover preview.
- Integrated `lens` filter options.
- `on_drop`/`on_connect` write-backs, with stateless `replace_of` for `cardinality: one`.
- Field-scoped `disambiguate_by` alias handling.

### EDT: Editor and inspector

**Text still to move**

##### Stage 4: CodeMirror sessions, live mirrors, Live Preview, and undo

**WebView / CodeMirror 6 spike gate** (`docs/spikes/stage-4-editor.md`).

- Require **`@codemirror/view >= 6.28.5`** for the `EditContext` leak fix.
- Wire **`EditorView.atomicRanges`**, not the deprecated `PluginField.atomicRanges`.
- Validate:
  - Boundaries between adjacent block `Decoration.replace` and point block widgets.
  - Mitigation of drag-selection flicker.
  - Effects of viewport clipping on in-app find and printing.
  - View-tree corruption telemetry (`ChildCursor.findPos`, `measureVisibleLineHeights`, `drawForLine`, `posAtCoords`).
- **Verify CJK IME on physical devices.** This is mandatory on all three engines (macOS WKWebView, Linux WebKitGTK, Windows WebView2) and covers:
  - Chinese Pinyin widget retention.
  - Korean IME blur during composition (regression for WebView2 `#5475`).
  - Hangul toggling (tracking WebView2 `#5637` under Tauri v2).
  - Safari-class atomic-widget selection behavior.
- **Do not adopt static-until-focus** for document mirrors. Mirrors use viewport-bounded live mounting; only `W6` canvas cards mount on focus.

**Sessions and live mirrors.**

- Keep one canonical session per `(vault_id, note_entity_id)`, with `LiveDoc` sync debounced at ~`150 ms`.
- Run synchronous WASM Comrak slice-split validation (`'wasm-unsafe-eval'` CSP) and path-scoped embed cycle guards.

**Live Preview.** Combine `Decoration.replace`, `StateField`, and `EditorView.atomicRanges`. Rebuild incrementally for changed ranges plus the viewport margin.

**Reload and undo.**

- Reload clean files directly, and use a three-way compare for dirty ones.
- Unify `Cmd+Z` across Markdown transactions and append-only catalog events. Undoing a first write emits `remove`, never `unset`.

### WRK: Workbench and styling

**Text still to move**

##### W1: Workbench

- Declared layouts: 11 panel kinds, a fallback 3-panel host, docks, and `follow_focus`.
- Command registry, palette, and keymap (`when` grammar).
- **Constructors** (`block.extract_to_note`).

### EXT: Extensions and CLI

**Text still to move**

##### W4: Extension sandbox

- **Contract:** ABI v1, manifest v1, and a fresh `Store` per call.
- **Limits:** `32 MiB` memory, `5M` fuel, and a `250 ms` watchdog at a `50 ms` epoch tick. Enforce them with a `ResourceLimiter`, a supervised ticker, and a `max_wasm_stack` guard.
- **Extension kinds:** `command`, `importer`, and `exporter`, enabled through `extensions-enabled.json`.
- **Read-only ontology host operations:** `ontology.get_schemes`, `ontology.get_predicates`, and `graph.traverse`.
- **Pooling:** Do **not** use the default 1,000-slot `PoolingAllocationConfig`, which trades RSS against a ~2x CPU cliff. Defer pooling until profiled.
- **`wasmi`:** Use only for rare cold hooks.

##### W5: CLI, migrations, and Ontology O3

- **`notes` CLI:** `index`, `validate`, `query`, `patch`, `migrate`, `transfer`, `catalog`, `doctor`, and `context`. It refuses notes with an unsaved draft (`note_has_unsaved_draft`).
- **Migrations** and context slices (with `lens`).
- **Integrated Ontology O3:**
  - `vocab/` packs surface in `[[` completion.
  - Optional export to lossy `rdf-1.1`/`turtle-1.1`, locally cached `json-ld-1.1`, and `csv-edges`.
  - SKOS lint is opt-in only.
  - RDF 1.2, JSON-LD 1.3, and SHACL 1.2 Rules are deferred.

### COL: Canvas and collaboration

**Text still to move**

##### W7: Collaboration

- Opt-in Yrs CRDT logs and a single-writer lease materializer.
- Retry backoff: `250 ms` base, `2x` factor, `30 s` cap, `+/-20%` jitter.
- Client-scoped Yrs `UndoManager`.
- Gated on dual-write reliability lessons.

### LIB: Encyclopedia Library

**Text still to move**

##### W8: Encyclopedia Library

- `L0–L4`, with read-only works in `<app-data>/library/`.
- `ref:` citations link as `reference` entities, and do not count toward `backlink_count`/`in_degree_distinct`.
- Companion: `docs/encyclopedia-library.md`.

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
| Catalog layout in sync folders | `1 file per event` (segments of `500` / `1 MiB` only outside sync folders, post-spike) | Internal and `catalog-sync.md` |
| Catalog checkpoint threshold | `1,000` events or `16 MiB` | Internal |
| `scope_ancestry` recursion guard | `128` max depth and a `visited` cycle guard (`\|` disallowed in IDs) | `docs/contracts/schema.sql` |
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
| **W1** | Stage 2, W2a *(editor panels need Stage 4)* | Workbench: layouts, commands, keymap, Constructors | [Details](#w1-workbench) |
| **W1b** | W1 | Layout maker | `docs/free-form-css.md` §4, §8–§9 |
| **W2a** | Stage 0 | Base tokens, cascade layers, Live Preview height probe, theme loader, `@scope` / `[data-scope-id]` isolation | `docs/spikes/w2a-theme-loader.md` |
| **W2b** | W2a | Native window materials behind `--window-material` (`none`, `auto`, `vibrancy`, `mica`, `acrylic`) | Reduced transparency falls back to `none` |
| **W2c** | W2a, W1, W5 *(`data-style` needs W3)* | Free-form CSS file (`themes/free-form.css`, off per device) and style maker | `docs/free-form-css.md` §5–§9, §22–§23 |
| **W3** | Stage 3 expressions, W2a | Visual rules (`[[style]]`), `--rule-*` tokens, `style_tag` → `data-style` (max 8 tags/item) | — |
| **W4** | W1 registry, Stage 2 patches, Stage 3 queries | Wasmtime extension sandbox | [Details](#w4-extension-sandbox) |
| **W5** | Stage 2 patches, Stage 3 queries | `notes` CLI, migrations, context slices, Integrated Ontology O3 | [Details](#w5-cli-migrations-and-ontology-o3) |
| **W6** | Stage 4 sessions, W1, Stage 3 predicates | Spatial canvas: Canvas2D/DOM required, WebGPU optional, focus-only cards, `on_connect` write-back | — |
| **W7** | Stage 4 sessions, undo | Opt-in Yrs collaboration | [Details](#w7-collaboration) |
| **W8** | Stage 2, Stage 3, W1, W2a | Encyclopedia Library | [Details](#w8-encyclopedia-library) |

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

---

## Appendix: live-index rekey status

This appendix is removed when the move finishes.

*As of December 2026.*

### Active PR stack

| PR | State | What it does | Next action |
| --- | --- | --- | --- |
| **PR 203** | Unmerged | Adds the new roadmap file | Merge first |
| **PR 204** | Unmerged | May overlap with index SQL, storage code, and Host bindings | Check the overlap before branching the rekey; land or rebase it first to avoid resolving conflicts twice |
| **PR 205** | Unmerged, stacked on PR 203 | Adds the reference schema as `docs/contracts/schema.sql`, with **13 verification tests passing locally** | Merge after PR 203; the live index still runs the old schema |

### Rebuild mechanism

The index already rebuilds automatically when the schema version changes, so the rekey needs no separate rebuild-on-version-mismatch migration step. It ships as a `user_version` bump.

Verify that the existing rebuild path:

- Builds into a temp file and swaps atomically, clearing stale `-wal`/`-shm` sidecars, rather than dropping tables in place.
- Leaves `drafts.sqlite` untouched.
- Runs `PRAGMA foreign_keys = ON` on **every** connection, reader and writer.
- Asserts runtime `SELECT sqlite_version()` in CI.

### Open contract gaps

These two items remain from the PR 205 checklist:

1. **`assertion_key` must stay stable when ordinals shift.** This requires the Rust key generator described in Rekey PR 1. SQL-only tests cannot cover it.
2. **Catalog qualifiers must survive an edge rebuild.** `assertion_qualifiers.edge_id` cascades on delete, so `catalog`/`pack` rows must have `edge_id IS NULL`. Enforce this with explicit `CHECK` constraints in `docs/contracts/schema.sql` ([the schema appendix](#appendix-sqlite-reference-schema)), not by convention alone, and add the delete/re-insert survival test.

### Rekey rollout

The rekey is split into four PRs. They are called Rekey PR 1–4 here to distinguish them from the GitHub PR numbers above.

#### Rekey PR 1: Contract tightening and standalone Rust primitives

*No live database change.*

**Schema constraints and tests.** Add the `assertion_qualifiers` `CHECK` constraints from Section 9, plus two tests:

- **Survival:**
  1. Insert an edge with one `child_block` qualifier (`edge_id` set) and one `catalog` qualifier (`edge_id = NULL`, same `assertion_key`).
  2. Delete the edge and re-insert it with a new `edge_id`.
  3. Assert that the `child_block` qualifier cascaded away, and that the `catalog` qualifier survived and re-joins on `assertion_key`.
- **Rejection:** Assert that a `catalog`/`pack` row with a non-null `edge_id` is rejected.

**Ordinal-free `assertion_key` generator.** Implement it as a standalone helper with a bullet-insert/reorder test. It applies these rules:

| Case | Key |
| --- | --- |
| Explicit `^anchor` or minted durable `block_id` | Hash `(source_entity_id, predicate, target_canonical_id, anchor_or_block_id)` |
| Relation is unique within its scope | Hash `(source_entity_id, predicate, target_canonical_id)` |
| Duplicate identical relation in one scope with no `^anchor` | Disambiguate with a normalized line/qualifier-content fingerprint, and emit a diagnostic suggesting `Make portable` (`^id`) before attaching catalog-backed qualifiers |

**Other standalone helpers.** Implement and unit-test:

- A canonical JSON object-key sorter, because SQLite `json()` preserves insertion order.
- UTC epoch normalization for `date`/`datetime` before writing `value_int`/`value_num`.
- Strict routing of `i64` to `value_int` and `f64` to `value_num`, never both.
- A guard ensuring `file_id` and `block_id` never contain `|`, which is the delimiter in `scope_ancestry.visited`.

#### Rekey PR 2: Live-index rekey and `user_version` bump

- Bump the schema version and switch live `index.sqlite` creation to `docs/contracts/schema.sql`.
- Update the writer/indexer and core queries together, in one pass:
  - `files`/`blocks`/`scopes`. `path_fold` is non-`UNIQUE` on POSIX, with a case-collision diagnostic, and `UNIQUE` only in case-insensitive mode.
  - `block_aliases`, with 1-hop chain flattening on `alias.add`.
  - `properties`.
  - `relation_edges`, using the `assertion_key` from Rekey PR 1.
  - `effective_*` views.
  - `note_link_metrics`.
- Keep Host response shapes temporarily compatible through a thin adapter, so UI diffs stay out of this PR.

#### Rekey PR 3: Host bindings and UI contract switch

- Expose explicit `status` values: `storage_conflict`, `duplicate_conflict`, `malformed_value`, `type_conflict`, and `invalid_type`.
- Split `in_degree_distinct` from `in_edge_count`.
- Remove the Rekey PR 2 adapter.
- **Protect `value_int` across JS IPC.** `JSON.parse()` rounds integers above `9007199254740992` (`2^53`), which silently breaks `value_int` precision on the frontend. Serialize values outside the safe range as strings (or tagged `i64` strings), not bare JSON numbers.
- Update the `record` inspector and diagnostics panels to show explicit conflict statuses instead of rendering missing values as empty.

#### Rekey PR 4: Ontology overlay tables and `cache_` differential tests

- Wire live reads and writes for `entities`, `schemes`, `concept_labels`, `entity_redirects`, `scope_schema_matches`, and `cache_inferred_edges`.
- Wire **Markdown-origin `assertion_qualifiers` only** (`span`/`child_block`). Keep `catalog`-origin qualifiers behind the [Dual-Authority Gate](#dual-authority-gate) until Rekey PR 1's reorder tests and Rekey PR 2's live rebuilds are proven in real use.
- Add randomized differential tests asserting that materialized `cache_` tables match the Section 9 oracle views across edits, deletes, and conflicts.

---

## Appendix: SQLite reference schema

This appendix is removed when the move finishes. [schema.sql](contracts/schema.sql) is the contract.

This is the reference for `docs/contracts/schema.sql`. The SQL is valid as written, including its `||` concatenation operators.

Three rules sit alongside the schema:

- **Qualifiers survive rebuilds.** The `assertion_qualifiers` `CHECK` constraints keep `edge_id = NULL` on `catalog`/`pack` rows, so those rows survive `relation_edges` rebuilds.
- **Canonicalize JSON in Rust.** SQLite's `json()` preserves object key order, so sort object keys in Rust before writing list items into `properties.value_text`.
- **Case collisions depend on the filesystem.** On POSIX, `idx_files_path_fold` stays non-`UNIQUE` so case collisions index cleanly and emit a diagnostic. In case-insensitive mode, enforce `UNIQUE` to match APFS and Windows defaults.

```sql
PRAGMA foreign_keys = ON;

-- 1. Files, Blocks, and Unified Scopes
CREATE TABLE files (
  file_id         TEXT PRIMARY KEY,
  path            TEXT NOT NULL UNIQUE,                  -- NFC vault-relative path
  path_fold       TEXT GENERATED ALWAYS AS (lower(path)) STORED, -- non-UNIQUE on POSIX (emit diagnostic); UNIQUE in case-insensitive mode
  title           TEXT NOT NULL,
  content_hash    TEXT NOT NULL,
  revision        INTEGER NOT NULL,
  modified        INTEGER,                               -- UTC Unix epoch ms (< 2^53)
  line_ending     TEXT NOT NULL CHECK (line_ending IN ('lf', 'crlf', 'cr', 'mixed'))
);

CREATE INDEX idx_files_path_fold ON files(path_fold);

CREATE TABLE blocks (
  block_id        TEXT PRIMARY KEY,
  file_id         TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  parent_id       TEXT,
  kind            TEXT NOT NULL CHECK (kind IN ('heading', 'paragraph', 'list_item', 'task', 'quote', 'callout', 'table', 'code')),
  heading_level   INTEGER CHECK (heading_level IS NULL OR heading_level BETWEEN 1 AND 6),
  heading_path    TEXT NOT NULL,
  authored_anchor TEXT,
  task_status     TEXT,
  task_counts     TEXT CHECK (task_counts IS NULL OR task_counts IN ('open', 'complete', 'excluded')),
  byte_start      INTEGER NOT NULL CHECK (byte_start >= 0),
  byte_end        INTEGER NOT NULL CHECK (byte_end >= byte_start),
  ordinal         INTEGER NOT NULL,
  UNIQUE (file_id, block_id),
  FOREIGN KEY (file_id, parent_id) REFERENCES blocks(file_id, block_id) ON DELETE CASCADE,
  CHECK (parent_id IS NULL OR parent_id <> block_id)
);

CREATE INDEX idx_blocks_file ON blocks(file_id, ordinal);
CREATE INDEX idx_blocks_parent ON blocks(file_id, parent_id);
CREATE UNIQUE INDEX idx_blocks_anchor ON blocks(file_id, lower(authored_anchor)) WHERE authored_anchor IS NOT NULL;

CREATE TABLE block_aliases (
  alias_id        TEXT PRIMARY KEY,
  canonical_id    TEXT NOT NULL
);

CREATE VIEW block_resolution AS
SELECT ba.alias_id AS query_id, b.block_id AS canonical_id, b.file_id, f.path AS file_path, b.byte_start, b.byte_end
FROM block_aliases ba
JOIN blocks b ON b.block_id = ba.canonical_id
JOIN files f  ON f.file_id  = b.file_id
UNION ALL
SELECT b.block_id AS query_id, b.block_id AS canonical_id, b.file_id, f.path AS file_path, b.byte_start, b.byte_end
FROM blocks b
JOIN files f ON f.file_id = b.file_id;

CREATE TRIGGER trg_blocks_no_file_id_collision
BEFORE INSERT ON blocks
BEGIN
  SELECT RAISE(ABORT, 'block_id collides with existing file_id')
  WHERE EXISTS (SELECT 1 FROM files WHERE file_id = NEW.block_id);
END;

CREATE TRIGGER trg_files_no_block_id_collision
BEFORE INSERT ON files
BEGIN
  SELECT RAISE(ABORT, 'file_id collides with existing block_id')
  WHERE EXISTS (SELECT 1 FROM blocks WHERE block_id = NEW.file_id);
END;

CREATE TRIGGER trg_blocks_no_cycle_insert
BEFORE INSERT ON blocks
WHEN NEW.parent_id IS NOT NULL
BEGIN
  SELECT RAISE(ABORT, 'cycle detected in blocks.parent_id')
  WHERE EXISTS (
    WITH RECURSIVE anc(id) AS (
      SELECT NEW.parent_id
      UNION
      SELECT b.parent_id FROM blocks b JOIN anc ON b.block_id = anc.id WHERE b.parent_id IS NOT NULL
    )
    SELECT 1 FROM anc WHERE id = NEW.block_id
  );
END;

CREATE TRIGGER trg_blocks_no_cycle_update
BEFORE UPDATE OF parent_id ON blocks
WHEN NEW.parent_id IS NOT NULL
BEGIN
  SELECT RAISE(ABORT, 'cycle detected in blocks.parent_id')
  WHERE EXISTS (
    WITH RECURSIVE anc(id) AS (
      SELECT NEW.parent_id
      UNION
      SELECT b.parent_id FROM blocks b JOIN anc ON b.block_id = anc.id WHERE b.parent_id IS NOT NULL
    )
    SELECT 1 FROM anc WHERE id = NEW.block_id
  );
END;

CREATE TABLE scopes (
  scope_id        TEXT PRIMARY KEY,
  file_id         TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  scope_kind      TEXT NOT NULL CHECK (scope_kind IN ('file', 'block')),
  UNIQUE (file_id, scope_id)
);

CREATE TRIGGER trg_files_scope_ins AFTER INSERT ON files
BEGIN
  INSERT INTO scopes (scope_id, file_id, scope_kind) VALUES (NEW.file_id, NEW.file_id, 'file');
END;

CREATE TRIGGER trg_blocks_scope_ins AFTER INSERT ON blocks
BEGIN
  INSERT INTO scopes (scope_id, file_id, scope_kind) VALUES (NEW.block_id, NEW.file_id, 'block');
END;

CREATE TRIGGER trg_blocks_scope_del AFTER DELETE ON blocks
BEGIN
  DELETE FROM scopes WHERE scope_id = OLD.block_id;
END;

-- 2. Properties & Conflict-Honest Effective Property Oracles
CREATE TABLE properties (
  prop_id         INTEGER PRIMARY KEY AUTOINCREMENT,
  file_id         TEXT NOT NULL,
  scope_id        TEXT NOT NULL,
  key             TEXT NOT NULL,
  value_text      TEXT,
  value_num       REAL,
  value_int       INTEGER,
  value_type      TEXT NOT NULL CHECK (value_type IN ('text', 'number', 'boolean', 'date', 'datetime', 'link', 'enum', 'list', 'unset')),
  origin          TEXT NOT NULL CHECK (origin IN ('frontmatter', 'line', 'span', 'catalog')),
  byte_start      INTEGER,
  byte_end        INTEGER,
  catalog_heads   TEXT,
  FOREIGN KEY (file_id, scope_id) REFERENCES scopes(file_id, scope_id) ON DELETE CASCADE,
  CHECK (origin <> 'catalog' OR (byte_start IS NULL AND byte_end IS NULL)),
  CHECK (value_type <> 'unset' OR (value_text IS NULL AND value_num IS NULL AND value_int IS NULL)),
  CHECK (value_type <> 'number' OR NOT (value_num IS NOT NULL AND value_int IS NOT NULL))
);

CREATE INDEX idx_properties_scope_key ON properties(file_id, scope_id, key);
CREATE INDEX idx_properties_key_val ON properties(key, value_text);

CREATE TABLE field_rules (
  file_id         TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  key             TEXT NOT NULL,
  merge_mode      TEXT NOT NULL DEFAULT 'override'
                  CHECK (merge_mode IN ('override', 'union', 'intersect', 'min', 'max')),
  PRIMARY KEY (file_id, key)
) WITHOUT ROWID;

CREATE VIEW scope_ancestry AS
WITH RECURSIVE chain(file_id, start_scope_id, ancestor_scope_id, depth, visited) AS (
  SELECT file_id, file_id, file_id, 0, '|' || file_id || '|' FROM files
  UNION ALL
  SELECT file_id, block_id, block_id, 0, '|' || block_id || '|' FROM blocks
  UNION ALL
  SELECT
    c.file_id,
    c.start_scope_id,
    COALESCE(b.parent_id, b.file_id),
    c.depth + 1,
    c.visited || COALESCE(b.parent_id, b.file_id) || '|'
  FROM chain c
  JOIN blocks b ON b.file_id = c.file_id AND b.block_id = c.ancestor_scope_id
  WHERE c.ancestor_scope_id <> c.file_id
    AND instr(c.visited, '|' || COALESCE(b.parent_id, b.file_id) || '|') = 0
    AND c.depth < 128
)
SELECT file_id, start_scope_id, ancestor_scope_id, depth FROM chain;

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
    WHEN MAX(value_type) = 'list' AND (MAX(value_text) IS NULL OR json_valid(MAX(value_text)) = 0 OR json_type(MAX(value_text)) <> 'array') THEN 'malformed_value'
    ELSE 'valid'
  END AS status
FROM properties
GROUP BY file_id, scope_id, key;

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
  r.file_id, r.scope_id, r.key,
  CASE WHEN r.status = 'valid' THEN p.value_text ELSE NULL END AS value_text,
  CASE WHEN r.status = 'valid' THEN p.value_num  ELSE NULL END AS value_num,
  CASE WHEN r.status = 'valid' THEN p.value_int  ELSE NULL END AS value_int,
  CASE WHEN r.status = 'valid' THEN p.value_type ELSE NULL END AS value_type,
  CASE WHEN r.status = 'valid' THEN p.origin     ELSE NULL END AS origin,
  r.source_scope_id, r.depth, 'structural' AS axis, r.status
FROM ranked r
LEFT JOIN properties p
  ON r.status = 'valid' AND p.file_id = r.file_id AND p.scope_id = r.source_scope_id AND p.key = r.key
WHERE r.rn = 1 AND r.status <> 'unset';

CREATE VIEW merge_walk AS
WITH raw AS (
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
  w.*,
  p.prop_id, p.value_text, p.value_num, p.value_int, p.value_type, p.origin
FROM raw w
LEFT JOIN properties p
  ON w.status = 'valid' AND p.file_id = w.file_id AND p.scope_id = w.source_scope_id AND p.key = w.key
WHERE w.unset_depth IS NULL OR w.depth < w.unset_depth;

CREATE VIEW combining_scope_diagnostics AS
SELECT
  file_id, scope_id, key, merge_mode,
  MIN(depth) AS nearest_depth,
  MAX(CASE WHEN status = 'storage_conflict' THEN 1 ELSE 0 END) AS has_storage_conflict,
  MAX(CASE WHEN status = 'duplicate_conflict' THEN 1 ELSE 0 END) AS has_duplicate_conflict,
  MAX(CASE WHEN status = 'malformed_value' THEN 1 ELSE 0 END) AS has_malformed_value,
  SUM(CASE WHEN merge_mode IN ('union','intersect') AND status = 'valid' AND value_type = 'list' THEN 1 ELSE 0 END) AS list_valid_cnt,
  SUM(CASE WHEN merge_mode IN ('union','intersect') AND status = 'valid' AND value_type <> 'list' THEN 1 ELSE 0 END) AS list_badtype_cnt,
  SUM(CASE WHEN merge_mode IN ('min','max') AND status = 'valid' AND value_type = 'number' AND (value_num IS NOT NULL OR value_int IS NOT NULL) THEN 1 ELSE 0 END) AS num_cnt,
  SUM(CASE WHEN merge_mode IN ('min','max') AND status = 'valid' AND value_type IN ('date','datetime') AND (value_num IS NOT NULL OR value_int IS NOT NULL) THEN 1 ELSE 0 END) AS temporal_cnt,
  SUM(CASE WHEN merge_mode IN ('min','max') AND status = 'valid' AND (value_type NOT IN ('number','date','datetime') OR (value_num IS NULL AND value_int IS NULL)) THEN 1 ELSE 0 END) AS extreme_badtype_cnt
FROM merge_walk
GROUP BY file_id, scope_id, key, merge_mode;

CREATE VIEW effective_list_properties AS
WITH c AS (
  SELECT * FROM merge_walk
  WHERE merge_mode IN ('union', 'intersect')
    AND status = 'valid'
    AND value_type = 'list'
    AND value_text IS NOT NULL
    AND json_valid(value_text) = 1
    AND json_type(value_text) = 'array'
), n AS (
  SELECT file_id, scope_id, key, merge_mode, COUNT(*) AS scopes, MIN(depth) AS depth
  FROM c
  GROUP BY file_id, scope_id, key, merge_mode
), typed_items AS (
  SELECT
    c.file_id, c.scope_id, c.key, c.prop_id,
    je.type AS jtype,
    CASE
      WHEN je.type IN ('object', 'array') THEN json(je.value)
      WHEN je.type = 'text' THEN json_quote(je.value)
      WHEN je.type = 'true' THEN 'true'
      WHEN je.type = 'false' THEN 'false'
      WHEN je.type = 'null' THEN 'null'
      WHEN je.type = 'integer' THEN CAST(je.value AS TEXT)
      WHEN je.type = 'real' THEN CASE WHEN instr(CAST(je.value AS TEXT), '.') = 0 AND instr(CAST(je.value AS TEXT), 'e') = 0 THEN CAST(je.value AS TEXT) || '.0' ELSE CAST(je.value AS TEXT) END
      ELSE json_quote(je.value)
    END AS item_json
  FROM c, json_each(c.value_text) AS je
), counted AS (
  SELECT file_id, scope_id, key, jtype, item_json, COUNT(DISTINCT prop_id) AS in_scopes
  FROM typed_items
  GROUP BY file_id, scope_id, key, jtype, item_json
), single_src AS (
  SELECT file_id, scope_id, key, MIN(source_scope_id) AS source_scope_id, MIN(origin) AS origin
  FROM c GROUP BY file_id, scope_id, key
), assembled AS (
  SELECT
    n.file_id, n.scope_id, n.key, n.merge_mode, n.scopes, n.depth,
    COALESCE((
      SELECT '[' || group_concat(k.item_json, ',') || ']'
      FROM (
        SELECT item_json, jtype FROM counted k
        WHERE k.file_id = n.file_id AND k.scope_id = n.scope_id AND k.key = n.key
          AND (n.merge_mode = 'union' OR k.in_scopes = n.scopes)
        ORDER BY jtype, item_json
      ) k
    ), '[]') AS value_text,
    CASE WHEN n.scopes = 1 THEN ss.source_scope_id ELSE NULL END AS source_scope_id,
    CASE WHEN n.scopes = 1 THEN ss.origin ELSE NULL END AS origin
  FROM n
  JOIN single_src ss ON ss.file_id = n.file_id AND ss.scope_id = n.scope_id AND ss.key = n.key
)
SELECT
  d.file_id, d.scope_id, d.key, d.merge_mode,
  CASE
    WHEN d.has_storage_conflict = 1 OR d.has_duplicate_conflict = 1 OR d.has_malformed_value = 1 OR d.list_valid_cnt = 0 THEN NULL
    ELSE a.value_text
  END AS value_text,
  CASE
    WHEN d.has_storage_conflict = 1 OR d.has_duplicate_conflict = 1 OR d.has_malformed_value = 1 OR d.list_valid_cnt = 0 THEN NULL
    ELSE a.source_scope_id
  END AS source_scope_id,
  CASE
    WHEN d.has_storage_conflict = 1 OR d.has_duplicate_conflict = 1 OR d.has_malformed_value = 1 OR d.list_valid_cnt = 0 THEN NULL
    ELSE a.origin
  END AS origin,
  COALESCE(a.depth, d.nearest_depth) AS depth,
  CASE
    WHEN d.has_storage_conflict = 1 THEN 'storage_conflict'
    WHEN d.has_duplicate_conflict = 1 THEN 'duplicate_conflict'
    WHEN d.has_malformed_value = 1 THEN 'malformed_value'
    WHEN d.list_valid_cnt = 0 AND d.list_badtype_cnt > 0 THEN 'invalid_type'
    ELSE 'valid'
  END AS status
FROM combining_scope_diagnostics d
LEFT JOIN assembled a
  ON a.file_id = d.file_id AND a.scope_id = d.scope_id AND a.key = d.key
WHERE d.merge_mode IN ('union', 'intersect');

CREATE VIEW effective_extreme_properties AS
WITH ranked AS (
  SELECT
    c.file_id, c.scope_id, c.key, c.merge_mode,
    c.value_text, c.value_num, c.value_int, c.value_type, c.source_scope_id, c.origin,
    c.depth AS win_depth,
    ROW_NUMBER() OVER (
      PARTITION BY c.file_id, c.scope_id, c.key
      ORDER BY
        CASE WHEN c.merge_mode = 'min' THEN COALESCE(c.value_int, c.value_num) END ASC,
        CASE WHEN c.merge_mode = 'max' THEN COALESCE(c.value_int, c.value_num) END DESC,
        c.depth ASC, c.source_scope_id ASC, c.origin ASC, COALESCE(c.value_text, '') ASC
    ) AS rn
  FROM merge_walk c
  WHERE c.merge_mode IN ('min', 'max')
    AND c.status = 'valid'
    AND c.value_type IN ('number', 'date', 'datetime')
    AND (c.value_num IS NOT NULL OR c.value_int IS NOT NULL)
)
SELECT
  d.file_id, d.scope_id, d.key, d.merge_mode,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 THEN r.value_text ELSE NULL END AS value_text,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 THEN r.value_num ELSE NULL END AS value_num,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 THEN r.value_int ELSE NULL END AS value_int,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 THEN r.value_type ELSE NULL END AS value_type,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 THEN r.origin ELSE NULL END AS origin,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 THEN r.source_scope_id ELSE NULL END AS source_scope_id,
  COALESCE(r.win_depth, d.nearest_depth) AS depth,
  CASE
    WHEN d.has_storage_conflict = 1 THEN 'storage_conflict'
    WHEN d.has_duplicate_conflict = 1 THEN 'duplicate_conflict'
    WHEN d.has_malformed_value = 1 THEN 'malformed_value'
    WHEN d.num_cnt > 0 AND d.temporal_cnt > 0 THEN 'type_conflict'
    WHEN (d.num_cnt + d.temporal_cnt) = 0 AND d.extreme_badtype_cnt > 0 THEN 'invalid_type'
    ELSE 'valid'
  END AS status
FROM combining_scope_diagnostics d
LEFT JOIN ranked r
  ON r.file_id = d.file_id AND r.scope_id = d.scope_id AND r.key = d.key AND r.rn = 1
WHERE d.merge_mode IN ('min', 'max');

CREATE VIEW effective_properties AS
SELECT file_id, scope_id, key, value_text, value_num, value_int, value_type, origin, source_scope_id, depth, axis, status
FROM effective_properties_override
UNION ALL
SELECT file_id, scope_id, key, value_text, NULL, NULL, 'list', origin, source_scope_id, depth, 'structural', status
FROM effective_list_properties
UNION ALL
SELECT file_id, scope_id, key, value_text, value_num, value_int, value_type, origin, source_scope_id, depth, 'structural', status
FROM effective_extreme_properties;

CREATE VIEW file_effective_properties AS
SELECT file_id, key, value_text, value_num, value_int, value_type, origin, status
FROM effective_properties
WHERE scope_id = file_id AND status = 'valid';

-- 3. Links, Relations, and Symmetric Metrics
CREATE TABLE links (
  link_id         INTEGER PRIMARY KEY AUTOINCREMENT,
  source_file_id  TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  source_block_id TEXT REFERENCES blocks(block_id) ON DELETE CASCADE,
  target_raw      TEXT NOT NULL,
  target_file_id  TEXT REFERENCES files(file_id) ON DELETE SET NULL,
  target_anchor   TEXT,
  is_embed        INTEGER NOT NULL DEFAULT 0 CHECK (is_embed IN (0, 1)),
  byte_start      INTEGER NOT NULL,
  byte_end        INTEGER NOT NULL
);

CREATE INDEX idx_links_target ON links(target_file_id);
CREATE INDEX idx_links_source ON links(source_file_id);

CREATE TABLE relation_edges (
  edge_id         INTEGER PRIMARY KEY AUTOINCREMENT,
  assertion_key   TEXT NOT NULL, -- stable anchor/content/occurrence key (NEVER bare sibling ordinal!)
  predicate       TEXT NOT NULL,
  source_file_id  TEXT NOT NULL,
  source_scope_id TEXT NOT NULL,
  target_raw      TEXT NOT NULL,
  target_file_id  TEXT REFERENCES files(file_id) ON DELETE SET NULL,
  origin          TEXT NOT NULL CHECK (origin IN ('authored', 'promoted', 'both')),
  byte_start      INTEGER,
  byte_end        INTEGER,
  FOREIGN KEY (source_file_id, source_scope_id) REFERENCES scopes(file_id, scope_id) ON DELETE CASCADE
);

CREATE INDEX idx_rel_edges_pred_src ON relation_edges(predicate, source_file_id);
CREATE INDEX idx_rel_edges_pred_tgt ON relation_edges(predicate, target_file_id);
CREATE INDEX idx_rel_edges_assertion ON relation_edges(assertion_key);

CREATE VIEW note_link_metrics AS
SELECT
  f.file_id,
  (SELECT COUNT(DISTINCT l.source_file_id) FROM links l WHERE l.target_file_id = f.file_id AND l.source_file_id <> f.file_id) AS backlink_count,
  (SELECT COUNT(DISTINCT (re.predicate || char(0) || re.source_file_id)) FROM relation_edges re WHERE re.target_file_id = f.file_id AND re.source_file_id <> f.file_id AND re.origin IN ('authored', 'promoted', 'both')) AS in_degree_distinct,
  (SELECT COUNT(*) FROM relation_edges re WHERE re.target_file_id = f.file_id AND re.source_file_id <> f.file_id AND re.origin IN ('authored', 'promoted', 'both')) AS in_edge_count
FROM files f;

-- 4. Integrated Ontology Overlay Tables & Diagnostics / FTS5
CREATE TABLE entities (
  entity_id       TEXT PRIMARY KEY,
  entity_kind     TEXT NOT NULL CHECK (entity_kind IN ('note','block','concept','external','reference')),
  scheme_id       TEXT,
  file_id         TEXT REFERENCES files(file_id) ON DELETE CASCADE,
  canonical_uri   TEXT,
  status          TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','deprecated','split','merged'))
);

CREATE TABLE entity_redirects (
  old_entity_id   TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  new_entity_id   TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  kind            TEXT NOT NULL CHECK (kind IN ('merged_into','split_into','replaced_by')),
  effective_year  INTEGER,
  PRIMARY KEY (old_entity_id, new_entity_id, kind),
  CHECK (old_entity_id <> new_entity_id)
) WITHOUT ROWID;

CREATE TRIGGER trg_redirects_no_cycle_ins
BEFORE INSERT ON entity_redirects
BEGIN
  SELECT RAISE(ABORT, 'cycle detected in entity_redirects')
  WHERE EXISTS (
    WITH RECURSIVE reach(id) AS (
      SELECT NEW.new_entity_id
      UNION
      SELECT er.new_entity_id FROM entity_redirects er JOIN reach ON er.old_entity_id = reach.id
    )
    SELECT 1 FROM reach WHERE id = NEW.old_entity_id
  );
END;

CREATE TRIGGER trg_redirects_no_cycle_upd
BEFORE UPDATE OF old_entity_id, new_entity_id ON entity_redirects
BEGIN
  SELECT RAISE(ABORT, 'cycle detected in entity_redirects')
  WHERE EXISTS (
    WITH RECURSIVE reach(id) AS (
      SELECT NEW.new_entity_id
      UNION
      SELECT er.new_entity_id FROM entity_redirects er JOIN reach ON er.old_entity_id = reach.id
    )
    SELECT 1 FROM reach WHERE id = NEW.old_entity_id
  );
END;

CREATE TABLE schemes (
  scheme_id       TEXT PRIMARY KEY,
  title           TEXT NOT NULL,
  base_uri        TEXT,
  pack_id         TEXT,
  origin          TEXT NOT NULL CHECK (origin IN ('vault','pack'))
);

CREATE TABLE concept_labels (
  label_id        INTEGER PRIMARY KEY AUTOINCREMENT,
  entity_id       TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  label           TEXT NOT NULL,
  lang            TEXT NOT NULL DEFAULT '',
  kind            TEXT NOT NULL CHECK (kind IN ('pref','alt','notation','symbol','hidden')),
  scope_note      TEXT,
  origin          TEXT NOT NULL CHECK (origin IN ('frontmatter','scheme','pack','catalog'))
);

CREATE INDEX idx_concept_labels_lookup ON concept_labels(label, lang, kind);
CREATE INDEX idx_concept_labels_entity ON concept_labels(entity_id);

CREATE TABLE assertion_qualifiers (
  qual_id          INTEGER PRIMARY KEY AUTOINCREMENT,
  assertion_key    TEXT NOT NULL,
  edge_id          INTEGER REFERENCES relation_edges(edge_id) ON DELETE CASCADE,
  key              TEXT NOT NULL,
  value_text       TEXT,
  value_num        REAL,
  value_int        INTEGER,
  value_type       TEXT NOT NULL CHECK (value_type IN ('text','number','boolean','date','datetime','link','enum','list','unset')),
  target_entity_id TEXT REFERENCES entities(entity_id) ON DELETE SET NULL,
  origin           TEXT NOT NULL CHECK (origin IN ('span','child_block','catalog','pack')),
  byte_start       INTEGER,
  byte_end         INTEGER,
  CHECK (origin NOT IN ('catalog', 'pack') OR (edge_id IS NULL AND byte_start IS NULL AND byte_end IS NULL)),
  CHECK (origin NOT IN ('span', 'child_block') OR edge_id IS NOT NULL),
  CHECK (value_type <> 'unset' OR (value_text IS NULL AND value_num IS NULL AND value_int IS NULL)),
  CHECK (value_type <> 'number' OR NOT (value_num IS NOT NULL AND value_int IS NOT NULL))
);

CREATE INDEX idx_qual_assertion ON assertion_qualifiers(assertion_key, key);

CREATE TABLE cache_inferred_edges (
  inf_id               INTEGER PRIMARY KEY AUTOINCREMENT,
  predicate            TEXT NOT NULL,
  source_entity_id     TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  target_entity_id     TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  depth                INTEGER NOT NULL CHECK (depth >= 1),
  rule_kind            TEXT NOT NULL CHECK (rule_kind IN ('inverse','symmetric','sub_property','chain','transitive','derived_rule')),
  rule_id              TEXT NOT NULL DEFAULT '',
  propagated_qual_json TEXT CHECK (propagated_qual_json IS NULL OR json_valid(propagated_qual_json) = 1),
  derivation_json      TEXT NOT NULL CHECK (json_valid(derivation_json) = 1),
  UNIQUE (predicate, source_entity_id, target_entity_id, rule_kind, rule_id)
);

CREATE INDEX idx_inf_pred_src ON cache_inferred_edges(predicate, source_entity_id);
CREATE INDEX idx_inf_pred_tgt ON cache_inferred_edges(predicate, target_entity_id);

CREATE TABLE scope_schema_matches (
  scope_id        TEXT NOT NULL,
  file_id         TEXT NOT NULL,
  schema_id       TEXT NOT NULL,
  priority        INTEGER NOT NULL,
  PRIMARY KEY (scope_id, schema_id),
  FOREIGN KEY (file_id, scope_id) REFERENCES scopes(file_id, scope_id) ON DELETE CASCADE
);

CREATE TABLE diagnostics (
  diag_id         INTEGER PRIMARY KEY AUTOINCREMENT,
  file_id         TEXT REFERENCES files(file_id) ON DELETE CASCADE,
  scope_id        TEXT,
  severity        TEXT NOT NULL CHECK (severity IN ('error', 'warning', 'info')),
  code            TEXT NOT NULL,
  message         TEXT NOT NULL,
  source_tag      TEXT NOT NULL,
  byte_start      INTEGER,
  byte_end        INTEGER
);

CREATE VIRTUAL TABLE note_fts USING fts5(
  file_id UNINDEXED,
  title,
  body,
  tags
);
```
