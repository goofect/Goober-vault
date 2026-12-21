---
id: MASTER-PLAN
title: Goober-vault — Master Architecture & Integrated Ontology Plan
status: active
supersedes: legacy-roadmap-D1-D157
date: 2026-12-20
revision: 3-hardened-rekey-status
---

# Goober-vault — Master Plan & Integrated Ontology Architecture (Hardened Rev 3)

This plan replaces the flat, chronological `D1–D157` decision log with an **artifact-typed documentation system** for a **single, cohesive Markdown notes app whose flagship superpower is integrated ontological mapping**.

Nothing feels bolted on: there is no "Ontology Mode," no separate "Concept Manager," and no parallel set of panels. You write plain Markdown notes, indent bullets, type `[[links]]`, and add `key:: value` lines—and the exact same editor, autocomplete, inspector, and views smoothly gain deeper ontological power whenever declarations exist in `.notes-app/`.

Revision 3 folds in:
- Current Goober-vault PR state (**PR 203**, **PR 204**, **PR 205**), the version-bump live-index rekey strategy, and the multi-PR rollout plan.
- Verified SQLite schema execution fixes, late-2026 dependency/CVE floors, cloud-sync/WebView/Wasmtime limits, and Semantic Web specification boundaries from `Notes App Roadmap Critique.docx`.
- The explicit `assertion_qualifiers` `CHECK` constraints ensuring `catalog`/`pack` rows keep `edge_id = NULL` so they survive edge rebuilds, plus the ordinal-free `assertion_key` contract.

Legacy `D#` IDs remain frozen at `D157` and mapped in Section 13.

---

## 0. Current Execution Status & Live-Index Rekey Plan (Dec 2026)

### Active PR Stack
- **PR 203** *(unmerged)*: Adds the new roadmap file. Must merge first.
- **PR 204** *(unmerged)*: Check overlap with index SQL, storage code, and Host bindings before branching the rekey; land or rebase first to avoid double conflict resolution.
- **PR 205** *(unmerged, stacked on PR 203)*: Adds the reference schema as `docs/contracts/schema.sql` with **13 verification tests passing locally**. The live index still runs the old schema.

### Rebuild Mechanism
- No separate rebuild-on-version-mismatch migration step is needed: the index already rebuilds automatically when the schema version changes. The live-index rekey ships as a `user_version` bump.
- Verify the existing rebuild path builds into a temp file and swaps atomically (clearing stale `-wal`/`-shm` sidecars) rather than dropping tables in-place, leaves `drafts.sqlite` untouched, runs `PRAGMA foreign_keys = ON` on **every** connection (reader and writer), and asserts runtime `SELECT sqlite_version()` in CI.

### Open Contract Gaps (From PR 205 Checklist)
1. **Ordinal-shift stability of `assertion_key`:** Requires the Rust key generator (rules below). Not covered by SQL-only tests.
2. **Catalog qualifiers surviving edge rebuild:** `assertion_qualifiers.edge_id` cascades on delete, so `catalog`/`pack` rows must have `edge_id IS NULL`. Enforce this via explicit `CHECK` constraints in `docs/contracts/schema.sql` (Section 9) rather than convention alone, and add the delete/re-insert rebuild survival test.

### Split PR Plan for the Live-Index Rekey
1. **PR 1 — Contract tightening + standalone Rust primitives *(no live DB change)***
   - Add the `assertion_qualifiers` `CHECK` constraints (Section 9) plus two tests: (a) insert an edge with one `child_block` qualifier (`edge_id` set) and one `catalog` qualifier (`edge_id = NULL`, same `assertion_key`), delete and re-insert the edge with a new `edge_id`, assert `child_block` cascaded away and `catalog` survived and re-joins on `assertion_key`; (b) assert a `catalog`/`pack` row with non-null `edge_id` is rejected.
   - Implement and unit-test standalone Rust helpers:
     - Ordinal-free `assertion_key` generator + bullet-insert/reorder test:
       1. Explicit `^anchor` or minted durable `block_id` → hash `(source_entity_id, predicate, target_canonical_id, anchor_or_block_id)`.
       2. Unique within scope → hash `(source_entity_id, predicate, target_canonical_id)`.
       3. Duplicate identical relation in one scope with no `^anchor` → disambiguate with a normalized line/qualifier-content fingerprint and emit a diagnostic suggesting `Make portable` (`^id`) before attaching catalog-backed qualifiers.
     - Canonical JSON object-key sorter (SQLite `json()` preserves insertion order).
     - UTC epoch normalization for `date`/`datetime` before writing `value_int`/`value_num`.
     - Strict `i64` → `value_int` vs. `f64` → `value_num` routing (never both).
     - Guard guaranteeing `file_id` and `block_id` never contain `|` (delimiter in `scope_ancestry.visited`).
2. **PR 2 — Live-index rekey + `user_version` bump**
   - Bump schema version and switch live `index.sqlite` creation to `docs/contracts/schema.sql`.
   - Update writer/indexer and core queries together in one pass: `files`/`blocks`/`scopes` (`path_fold` non-`UNIQUE` on POSIX with case-collision diagnostic; `UNIQUE` only in case-insensitive mode), `block_aliases` with 1-hop chain flattening on `alias.add`, `properties`, `relation_edges` (using PR 1's `assertion_key`), `effective_*` views, and `note_link_metrics`.
   - Keep Host response shapes temporarily compatible via a thin adapter so UI diffs stay out of this PR.
3. **PR 3 — Host bindings & UI contract switch**
   - Expose explicit `status` (`storage_conflict`, `duplicate_conflict`, `malformed_value`, `type_conflict`, `invalid_type`), split `in_degree_distinct` / `in_edge_count`, and remove the PR 2 adapter.
   - **JS IPC boundary for `value_int`:** `JSON.parse()` rounds integers above `9007199254740992` (`2^53`), silently breaking `value_int` precision on the frontend. Serialize out-of-safe-range `value_int` values as strings (or tagged `i64` strings) across IPC rather than bare JSON numbers.
   - Update `record` inspector / diagnostics panels to surface explicit conflict statuses instead of rendering missing values as empty.
4. **PR 4 — Ontology overlay tables & `cache_` differential tests**
   - Wire live reads/writes for `entities`, `schemes`, `concept_labels`, `entity_redirects`, `scope_schema_matches`, `cache_inferred_edges`, and **Markdown-origin `assertion_qualifiers` (`span`/`child_block`) only**. Keep `catalog`-origin qualifiers behind the Dual-Authority Gate until PR 1's reorder tests and PR 2's live rebuilds are proven in real use.
   - Add randomized differential tests asserting materialized `cache_` tables match the Section 9 oracle views across edits, deletes, and conflicts.

---

## 1. What This App Does (One Unified Notes Experience)

This is a **local-first Markdown notes app** where rich, cross-disciplinary knowledge mapping grows naturally out of everyday note-taking:

1. **Plain-Text Authoring & Live Preview:** Edit Markdown notes with inline syntax hiding, math/table rendering, block-level transclusions (`![[Note#^id]]`), and live mirrors where editing an embedded block updates the source note directly.
2. **Properties, Qualifiers & Inheritance:** Attach metadata via YAML frontmatter, `key:: value` lines, inline `[key:: value]` spans, nested child bullets under a link, or app-only catalog events. Values inherit structurally (file root -> heading -> block), validate against user-declared JSON Schemas without blocking saves, and show up in the regular `record` inspector.
3. **Seamless Ontological Mapping:** Every ontological capability lives *inside* normal note surfaces rather than a separate tool:
   - **Typing & facets** appear in the regular `record` inspector (matching notes *and* headings/blocks automatically).
   - **Qualified relations** are just indented bullets or `[key:: value]` spans right under a link (`- depends_on:: [[X]]` + `  - since:: 2024`).
   - **Homonyms, multilingual labels & external vocab packs** appear directly inside `[[` autocomplete and hover previews (e.g., `Field (abstract algebra)` vs. `Field (physics)`).
   - **Inference & hierarchies** appear inside ordinary `Tree`, `Graph`, `Table`, and `record` views alongside written links, with a subtle hover trace explaining *why* an implied link is there.
   - **Epistemic lenses** are just the regular filter bar inside views, view blocks, and `notes context` (filtering by discipline, perspective, date, or asserted vs. inferred edges).
4. **Queries, Formulas & Live Views:** Run bounded, safe expressions (never raw SQL) to compute rollups, derived properties, derived edges, and live `table`, `list`, `board`, `tree`, and `graph` views—both as workspace panels and embedded inside notes as fenced `view` blocks.
5. **Spatial & Collaborative Workspaces:** Arrange notes, blocks, and live views on an infinite 2D canvas where connectors write typed predicate edges back to notes; define layouts, themes, rules, and keymaps declaratively; and optionally co-edit via Yrs CRDTs.
6. **Automation, Interop & Reference Libraries:** Script, validate, query, patch, migrate, and export (optional, lossy `rdf-1.1`/`turtle-1.1`, locally cached `json-ld-1.1`, and `csv-edges`) headlessly via the `notes` CLI; compile deterministic context slices; run sandboxed WASM extensions; and mount read-only reference works (`library/`, W8) and vocabulary packs (`vocab/`).

### Explicit Trade-Off Anchor (Lessons from Precedents)

| Precedent | Key Lesson Adopted | Deliberate Guardrail in This App |
| --- | --- | --- |
| **Logseq DB transition** | Dual-write sync between live DB and Markdown files raced with external edits; as of May 2026, Logseq's Markdown Mirror remained one-way only. | **Markdown wins for prose & authored properties.** Sidecar `catalog` holds IDs and opt-in app-only fields only, never shadowing Markdown text. |
| **Obsidian Bases** | Dropping inline/block parsing unlocked near-instant views on huge vaults. | File-root views read fast materialized `cache_` tables; inline/block parsing stays bounded and incremental with zero blocking on saves. |
| **Dataview / Datacore** | Heavy in-note JS queries degraded responsiveness and stalled release velocity (`0.5.70` Apr 2025; Datacore `v0.1.29` Mar 2026). | Bounded Rust expression language (no runtime JS queries in core views) with hard per-cell scan limits. |
| **Anytype & Tana** | Encrypted Protobuf / proprietary graph stores enable rich types and CRDTs, but break plain-text sovereignty and clean Markdown round-trips. | Plain Markdown + optional `.notes-app/` declarations stay human-readable and Git-diffable even if every app database is deleted. |
| **SilverBullet** | Embedding `${lua}` runtime expressions couples note readability to one engine and blocks native C libraries like LPeg. | Executable queries live strictly inside fenced `view` blocks or `.notes-app/views/*.json`; notes stay portable Markdown. |

---

## 2. Code Architecture (Modular Monolith with a Micro-Kernel Core)

Under the hood, **code modularity does not mean product separation**. The codebase is a **modular monolith in Rust with a micro-kernel-inspired core**, compiled into one binary shared identically by the desktop app and the `notes` CLI.

The core stays strictly about **notes** (files, blocks, links, properties, sessions, patches, catalog). Ontological capabilities plug directly into the *existing* index, autocomplete, inspector, and view pipelines—quiet when a vault is plain Markdown, immediately active when declarations exist.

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

- **Notes-first micro-kernel:** Zero hardcoded note types, disciplines, predicates, views, or panels. Delete every declared file in `.notes-app/` and what remains is still a complete, fast, portable Markdown notes app.
- **Single-writer / multi-reader SQLite:** Writes funnel through one writer thread maintaining transactional `cache_` tables; reads use a separate read-only connection. Saves never wait on indexing.
- **Sandboxed edge extensibility:** Third-party code runs outside the kernel in a fresh Wasmtime `Store` per call with bounded memory, fuel, and wall-clock time—sized conservatively so pooling does not balloon idle RSS.
- **Dependency baseline:** Target `rusqlite 0.44.0` / `libsqlite3-sys 0.41.0` (bundled SQLite `3.55.0`; SQLCipher `4.22.0` if ever enabled; note `rusqlite 0.44.0` hits an `auto_extension` compile error if combined with `libsqlite3-sys`'s `loadable_extension` feature), Comrak `1.2+`/`1.3+` (with `ammonia` + CSP if raw HTML is permitted, since `tagfilter` was removed in `0.56.0`), and `@codemirror/view >= 6.28.5` (fixing the Chrome `EditContext` leak on `destroy()`).

---

## 3. Artifact-Typed Documentation System

Every document has one job. Never mix architecture bets, present-tense rules, data contracts, bug fixes, and proposals in a single flat list.

| Artifact Type | Location | Purpose |
| --- | --- | --- |
| **Core Invariants** | Section 4 (below) | Non-negotiable rules checked across every subsystem |
| **ADRs** | `docs/adr/####-<slug>.md` | ~18 immutable records of high-stakes trade-offs (context, rejected options, consequences) |
| **Living Spec** | `docs/spec/*.md` | Present-tense system behavior with zero chronology and zero inline `D#` tags |
| **Device Retirement Spec** | `docs/spec/device-retirement.md` | Standalone protocol for device retirement, cut-offs, checkpoint pruning, and returning devices |
| **Executable Contracts** | `docs/contracts/` | Single source of truth: `schema.sql`, `*.schema.json`, `defaults.toml`, expression EBNF |
| **Fixture Catalogs** | `fixtures/` | Executable Given/When/Then proof (modeled on `fixtures/extensions/catalog.json`) |
| **Spikes** | `docs/spikes/*.md` | Per-OS/provider empirical ledgers (`catalog-sync.md`, `stage-4-editor.md`, `w2a-theme-loader.md`, `yaml-corpus.md`) |
| **Companion Guides** | `docs/how-the-app-works.md`, `docs/build-playbook.md`, `docs/free-form-css.md`, `docs/encyclopedia-library.md` | Plain-English design walkthroughs, build slices, styling/makers, and W8 Encyclopedia Library |

---

## 4. Core Invariants

| ID | Rule |
| --- | --- |
| **INV-PORT-01** | **Markdown is portable truth.** Note content, authored `^block-id` anchors, and portable properties (`frontmatter`, `key:: value`, inline spans, nested child qualifiers) stay readable in plain Markdown tools. |
| **INV-DIR-01** | **`.notes-app/` is the sole app directory inside a vault.** All other hidden directories are ignored by the indexer. There is no `.vault/` directory and no special-cased third-party tool directory. |
| **INV-IDX-01** | **SQLite is derived, per-user, outside the vault, and deletable.** Note and block IDs are minted in the catalog and projected into SQLite; rebuilding the index never changes an identity. |
| **INV-IDX-02** | **Hardened SQLite floor.** Every app-owned SQLite DB asserts runtime `SELECT sqlite_version()` is `>= 3.54.1` (target `3.55.0`; refusing `< 3.54.0`, `3.52.x`, and `3.54.0`) at startup and in CI. |
| **INV-PARSE-01** | **Comrak is authoritative; Lezer is presentation-only.** Core, indexing, and slice-split validation share the exact Comrak version and options. `@lezer/markdown` never supplies indexed ranges. |
| **INV-CORE-01** | **Rust owns structure, validation, inference, formulas, and patching.** UI/CLI never send raw SQL or formula strings for execution; they send typed specs, IDs, and revisions. |
| **INV-OFFSET-01** | **One offset boundary.** All UTF-16 <-> UTF-8 and line-ending conversions go exclusively through `SourceOffsetMap`. No UI module performs byte arithmetic. |
| **INV-SAFE-01** | **Never silently merge, overwrite, crash, or truncate.** Stale revisions conflict. Malformed property JSON produces `malformed_value` rather than crashing queries. Limit breaches yield a diagnostic and `null` (or view error), never a partial result. |
| **INV-CONFLICT-01** | **Never mask conflicts behind `'valid'`.** Combining modes (`union`, `intersect`, `min`, `max`) and `override` must surface `storage_conflict`, `duplicate_conflict`, `malformed_value`, `type_conflict`, and `invalid_type` explicitly—never returning an ancestor value stamped `'valid'`. |
| **INV-ANCHOR-01** | **No ordinal-based durable keys.** Catalog qualifiers and external references never attach to hashes derived from bare sibling ordinals (`src\|pred\|tgt\|ordinal`), which break when inserting items above a relation. |
| **INV-PROG-01** | **Progressive enhancement.** Native window materials, CSS `@scope`, anchor positioning, view transitions, and WebGPU are enhancements; correctness and readability never depend on them. |
| **INV-SYNC-01** | **Synced vs. device-local separation.** Synced: vault `.md` and `.notes-app/`. Device-local: `index.sqlite`, `drafts.sqlite`, `device.json`, `sync.json`, journals, `contexts-cache/`, `library/`, `vocab/`, `extensions-enabled.json`, `dismissed-reviews.json`, `workspace-state.json`. |
| **INV-SYNC-02** | **Eviction and conflict copies never delete or abort.** Cloud-placeholder / dataless files hydrate on demand with bounded concurrency and never trigger deletions. Sync conflict copies (`conflicted copy`, `.sync-conflict-*`, `ops-2.jsonl`) are logged and surfaced—never allowed to abort workspace open—and temp namespaces (`.syncthing.*`, `~syncthing~`) are ignored. |
| **INV-OPEN-01** | **Declare, don't hardcode.** Core code names no note type, discipline, property, predicate, view, or panel. Only closed interop keys (`tags`, `aliases`) and read-only intrinsic file fields (`name`, `path`, `modified`) exist in code. Deleting every declared file leaves a working notes app. |
| **INV-PLAT-01** | **Platform-scoped claims.** Every pass/spike result applies strictly to the OS/webview tested (macOS WKWebView, Windows WebView2, Linux WebKitGTK). Simulated IME counts as `partial`; `pass` requires physical-device CJK IME verification. |
| **INV-SPEC-01** | **Spec vs. code authority.** Vault/interop formats follow the spec; internal implementation details follow the code (and update the spec). |

---

## 5. Canonical Filesystem Layout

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

---

## 6. Integrated Ontological Capabilities (Inside Everyday Note Surfaces)

No separate ontology app, no forced forms. Every capability enriches normal Markdown notes progressively:

| Tier | What You Write in a Note | What the Same App Surfaces Automatically |
| --- | --- | --- |
| **1. Plain prose** | `[[Entropy]]` | Backlinks, hover preview, graph edge |
| **2. Typed / promoted edge** | `generalizes:: [[Clausius Entropy]]` or link under a `promote` heading | Typed `relation_edges` row, `Tree`/`Graph` view edge, domain/range check |
| **3. Qualified edge** | `- isomorphic_to:: [[info:Shannon Entropy]]` + indented `  - conditions:: ...` / `  - source:: [..](ref:...)` | `assertion_qualifiers` attached via stable anchor/content `assertion_key` (never bare ordinal); shown inline in `record` & hover cards |
| **4. Facet-typed note or block** | Frontmatter or block properties matching 1+ schemas (`applies_to: "note" \| "block" \| "both"`) | Compatible constraints compose inside the regular `record` inspector; `x-notes.{ontology,storage,ui}` keeps concerns clean |
| **5. Cross-discipline algebra & interop** | `sub_property_of`, `property_chain`, `disjoint_with`, `cycle_policy`, `schemes/*.json`, `vocab/` packs | Implied edges appear inside normal views with hover provenance traces (`derivation_json`); homonym labels & external terms appear directly inside `[[` completion; CLI exports lossy `rdf-1.1` / `turtle-1.1` / locally cached `json-ld-1.1` / `csv-edges` |

### Key Integration & De-Risking Rules
- **Dual-Authority De-Risking Gate (before Phase O2 catalog qualifiers):** Ship Stage 0–2 with Markdown strictly authoritative for content, properties, and child-bullet qualifiers, using `catalog` strictly for minted IDs and opt-in schema-declared `storage: app` properties. Only widen `catalog`-backed qualifiers on `relation_edges` once PR 1's `CHECK` constraints, edge-rebuild survival test, and anchor/content `assertion_key` reorder tests pass and prove zero drift in live use.
- **Notes remain first-class:** `entities` is a lightweight index lookup table bridging notes, blocks, optional non-file terms, external IRIs, and W8 `ref:` links so `[[` completion and graphs treat them seamlessly—without turning every note into an abstract database record.
- **Metrics never drift:** `backlink_count` counts distinct other notes linking/embedding the target (no self-edges). `in_degree_distinct` counts distinct `(predicate, source_file_id)` pairs from other notes on stored `relation_edges`, and `in_edge_count` counts stored non-self incoming edge multiplicity (never virtual inverse/symmetric or inferred rows).
- **Open-world validation:** Legitimate cycles exist in academic domains (dualities, mutual definitions). `cycle_policy` defaults to `warn`, never blocking saves or indexing.
- **Semantic Web interop boundary:**
  - *Supported (optional, explicitly lossy adapters):* **RDF 1.1 / Turtle 1.1** and **JSON-LD 1.1** using **locally cached `@context`s only** (never runtime HTTP fetching, which can run orders of magnitude slower than plain JSON parsing, pull `1.5 MB+` contexts such as `schema.org`, and add SSRF exposure).
  - *Export lint only:* **SKOS** integrity rules (`S13`, `S14`, `S27`) and non-transitive `skos:broader` clash with casual personal tagging; expose them strictly as optional export diagnostics (`info`/`warning`), never vault constraints.
  - *Deferred until finalized and supported by mainstream libraries:* **RDF 1.2** triple terms (`<<(...)>>` / `rdf:reifies`), **JSON-LD 1.2 / 1.3**, and **SHACL 1.2 Rules**.
- **Filter bars are the lenses:** Saved views, fenced `view` blocks, and `context.compile` accept an optional `lens` (`schemes`, `qualifier_filter`, `include_inferred`, `max_inference_hops`, `as_of`) directly inside the normal view filter bar.

---

## 7. Staged Implementation Plan

### Stage 0 — Baseline & Storage Safety
- Preserve baseline: single SQLite writer thread, parallel Comrak parsing, separate read-only index connection, virtualized file tree.
- **Hardened SQLite version & Cargo gate:** Target `rusqlite 0.44.0` / `libsqlite3-sys 0.41.0` (bundling SQLite `3.55.0`; MSRV Rust `1.88`/`1.89`). Startup and CI assert runtime `SELECT sqlite_version() >= 3.54.1` (closing the WAL-reset bug since `3.7.0`, withdrawn `3.52.0`, the Oct 30, 2026 CVE wave `< 3.54.0` including `CVE-2026-119375`/`RUSTSEC-2026-0459`, `CVE-2026-11822` `< 3.53.2`, and the `3.54.0` 32-bit heap overflow; `3.55.0` adds `SQLITE_LIMIT_CTES`). Audit lockfiles for `links = "sqlite3"` version blockers (`sqlx-sqlite 0.9.0`, `matrix-sdk-sqlite 0.19.1`, `sqlcipher-src`) and prevent silent transitive downgrades. Note `ALTER TABLE` in `3.53.0+` adds/removes `NOT NULL` and `CHECK`, but still requires manual table rebuilds for column type changes, `UNIQUE`, or foreign keys.
- Enforce local non-roaming app-data dir for `index.sqlite` (`synchronous = NORMAL`) and `drafts.sqlite` (`synchronous = FULL`). Refuse paths inside vaults or remote/UNC/network drives (never place `-wal` files on synced or remote mounts). Fall back to a live in-memory read-only vault when no local folder is writable.
- **Advisory lock realism:** Treat OS `flock()`/`fcntl()`/`lockf()` strictly as cooperative best-effort guards on local files—never as guarantees against non-cooperative external editors, BSD NFS no-ops, Linux NFS (`>= 2.6.12`) / SMB (`>= 5.5`) byte-range emulation quirks, `fork()` ownership bugs, lock-upgrade races, NFSv3 NLM stale locks, NFSv4.x lease drops, or `mmap` incompatibility. Revision checks remain the true write guard.

### Stage 1 — Identity, Catalog, Transfer & Cloud-Sync Resilience
- `.notes-app/vault.json` identity (`Back up and recreate` banner on invalid/unwritable file).
- **Sync-safe catalog layout:** Emit **1 immutable file per event** inside any detected/declared sync folder (and keep segment rollover at `500` events / `1 MiB` strictly off synced folders until a provider passes every scenario in `docs/spikes/catalog-sync.md`).
- **Non-aborting conflict-copy & temp handling:** On startup/watch, never abort workspace open on an unparseable or conflicted filename. Skip/quarantine unrecognized files with a warning, ignore Syncthing temp namespaces (`.syncthing.*`, `~syncthing~`), deduplicate re-ingested event IDs, and flag probable sibling conflict copies (`conflicted copy`, `.sync-conflict-*`, `ops-2.jsonl`) for manual review. Warn against multi-file metadata corruption across offline Syncthing devices.
- **Dataless / cloud-eviction handling:** Check APFS `SF_DATALESS` before reading (setting `IOPOL_MATERIALIZE_DATALESS_FILES_OFF` and handling `EDEADLK` cleanly, noting that `stat`/`getattrlist` still materialize dataless parent directories) and Windows `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS` (OneDrive on macOS `12.3+` enforces APFS + Files On-Demand under `~/Library/CloudStorage/...`). Hydrate with bounded concurrency and visible progress instead of hanging, and flag suspicious 0-byte overwrites without silently wiping index history.
- Checkpoints at `1,000` events / `16 MiB`, ordered by vector-clock dominance.
- **Device retirement, cut-offs, checkpoint pruning, and returning-device reconciliation:** specified exclusively in `docs/spec/device-retirement.md`.
- Position-independent block fingerprinting, internal `(device_id, local_counter)` IDs, derived orphan/relink reviews in `diagnostics` (`dismissed-reviews.json`).
- Read-only verified import (BLAKE3, skips symlinks, never overwrites), plain Markdown export (omits `.notes-app/`), BLAKE3-verified workspace backups (excludes all device-local files except opt-in `drafts.sqlite` snapshot).

### Stage 2 — Offsets, Patching, Metadata & Integrated Enrichment (O1)
- **Comrak authority & hardening:** Align on Comrak `1.2+`/`1.3+` (`ofm_comments`, `ofm_callouts`, `ofm_block_ids`, `math_dollars_block`, `grid_table`). Account for Comrak's non-incremental `typed_arena` + `RefCell` architecture and `try_parse_document` cancelling every 256 steps. Sanitize via `ammonia` + CSP anywhere raw HTML is enabled (`tagfilter` removed in `0.56.0`). Include regression fixtures for autocompleted table cell `sourcepos`, same-line `$$...$$` math breaking downstream wikilinks, and multiple frontmatter wikilinks requiring YAML list type.
- `SourceOffsetMap` (LF/CRLF/lone CR/mixed, BOM, invalid UTF-8 read-only).
- **Lossless YAML writer selection (`docs/spikes/yaml-corpus.md`):** Exclude archived `serde_yaml` (`0.9.34+deprecated`), unmaintained `yaml-rust` (`RUSTSEC-2024-0320`), and deprecated `serde_yml` (`0.0.13` shim). Benchmark **`yamlpath` + `yamlpatch` (`1.32.0`)** against **`oneyaml` (`1.2.0`)**, keeping `yaml-edit`, `noyalib`, and `yaml-rt-core` (`0.3.2`) as baselines. Corpus covers colons, leading zeros, tabs, YAML 1.1 booleans (`yes`/`no`/`on`/`off`), multi-doc `---`/`...`, custom tags (`!expr`), anchors/aliases (`&`/`*`), alias-expansion resource budgets, non-string keys (`true: true`), flow vs. block lists, and frontmatter wikilink lists.
- Lossless span-preserving Markdown/YAML patcher (`property.value`, `property.add`, `property.remove`, `task.toggle`; keeps `^id` last).
- Deterministic 8-char base32 `Make portable` anchors and 6-step journaled block moves (Finish / Dismiss recovery, never deletes text).
- Property extraction (`frontmatter`, `line`, `span`, `catalog`), `!unset` sentinel vs. `remove`, `merge` modes (`override`, `union`, `intersect`, `min`, `max`), task status map (`tasks.json`).
- **Integrated Ontology O1:** Plug hardened `entities`, `schemes`, `concept_labels`, `entity_redirects` (insert/update cycle-guarded), and `scope_schema_matches` (`applies_to: note | block | both`, `x-notes.{ontology,storage,ui}`) directly into indexing, `[[` completion, and schema matching.
- Inspector (`record` panel) in Stage 2's minimal fixed 3-panel host, supporting direct/collapsed tiers, empty `required`/`prompt` slots, and array item controls.

### Stage 3 — Queries, Qualifiers, Inference (O2) & Views
- Bounded Rust expression evaluator (optional identical SQL pushdown). Limits: `4,096 B`, `128` AST nodes, depth `16`, `4` nested filters, `10,000` scan rows/cell.
- `nearest()`, `diagnostic_count`, `task_progress`, `backlink_count`, `in_degree_distinct` / `in_edge_count`, derivation rules (`[[derive]]`), **derived edges (`[[derive_edge]]`)**, and schema `formula` precedence (`authored/app` > `derived` > `seed default`).
- **Hardened Ontology O2 (post Dual-Authority Gate):** Attach `assertion_qualifiers` keyed by **anchor- or content-stable `assertion_key`** (never bare sibling ordinal!). Add predicate algebra (`sub_property_of`, `property_chain`, `asymmetric`, `irreflexive`, `disjoint_with`, `cycle_policy`), deduplicated `cache_inferred_edges` with `derivation_json` traces, and `oracle_inferred_edges`.
- **Strict oracle semantics:** Combining views validate `json_valid()`/`json_type()='array'`, distinguish `(jtype, canonical_json)` (`1` vs. `1.0` vs. `true` vs. `"1"` vs. `null` vs. objects), canonicalize object key ordering in Rust before indexing, emit explicit conflict/malformed/type statuses instead of hiding them behind `'valid'`, reject mixed `number` vs. `date`/`datetime` in `min`/`max` (`type_conflict`), store exact integers above `2^53` in `value_int` (mutually exclusive with `value_num` on numbers; serialized safely across JS IPC), normalize calendar dates in UTC, break ties deterministically without `prop_id`, and preserve single-scope `origin`/`source_scope_id`.
- Materialized `cache_block_ancestry`, `cache_effective_properties`, `cache_relation_closure`, `cache_promoted_edges`, `note_fts` verified against hardened Section 9 views / Rust oracles.
- Saved views (`table`, `list`, `board`, `tree`, `graph`), in-memory views with intrinsic file fields (`name`, `path`, `modified`), fenced `view` blocks (max 20 rows static in hover preview), integrated `lens` filter options, `on_drop`/`on_connect` write-backs (stateless `replace_of` for `cardinality: one`), and field-scoped `disambiguate_by` alias handling.

### Stage 4 — CodeMirror Sessions, Live Mirrors, Live Preview & Undo
- **Hardened WebView / CodeMirror 6 spike gate (`docs/spikes/stage-4-editor.md`):**
  - Require **`@codemirror/view >= 6.28.5`** (`EditContext` leak fix) and wire **`EditorView.atomicRanges`** (not deprecated `PluginField.atomicRanges`).
  - Validate adjacent block `Decoration.replace` + point block widget boundaries, drag-selection flicker mitigation, viewport-clipping implications for in-app find & printing, and view-tree corruption telemetry (`ChildCursor.findPos`, `measureVisibleLineHeights`, `drawForLine`, `posAtCoords`).
  - **Mandatory physical-device CJK IME verification** on all three engines (macOS WKWebView, Linux WebKitGTK, Windows WebView2): Chinese Pinyin widget retention, Korean IME blur-during-composition (regression for WebView2 `#5475`), Hangul toggling (tracking WebView2 `#5637` under Tauri v2), and Safari-class atomic-widget selection behavior.
  - **Static-until-focus is not adopted** for document mirrors; mirrors use viewport-bounded live mounting, while `W6` canvas cards mount on focus only.
- Canonical session per `(vault_id, note_entity_id)` with debounced ~`150 ms` `LiveDoc` sync.
- Synchronous WASM Comrak slice-split validation (`'wasm-unsafe-eval'` CSP) and path-scoped embed cycle guards.
- Live Preview `Decoration.replace` + `StateField` + `EditorView.atomicRanges`, rebuilt incrementally for changed ranges + viewport margin.
- Clean reload / dirty three-way compare; unified `Cmd+Z` across Markdown transactions and append-only catalog events (undoing a first write emits `remove`, never `unset`).

---

## 8. Workstreams Matrix (`W1`–`W8`, plus `W1b`, `W2b`, `W2c`)

**Sequence:** `Stage 0` -> `Stage 1–2 (+ O1)` -> `Stage 3 (+ O2) || W2a` -> `Stage 4 (spike gate)` -> `W1` -> `W5 (+ O3)` -> `W2b` -> `W4` -> `W3` -> `W6` -> `W7`
*(Parallelizable: `W1` reader/fallback/docks/palette/keymap need only Stage 2 + W2a. `W1b` and `W2c` run beside remaining workstreams once prerequisites land. `W8` needs Stage 2, Stage 3, W1, W2a — Stage 4 is not required. Defer `W7` Yrs co-editing and heavy Wasmtime pooling tuning until the core Markdown + integrated ontology loop proves out in daily use.)*

| WS | Starts After | Delivers | Companion / Notes |
| --- | --- | --- | --- |
| **W1** | Stage 2, W2a *(editor panels need Stage 4)* | Declared layouts (11 panel kinds, fallback 3-panel host, docks, `follow_focus`), command registry, palette, keymap (`when` grammar), **Constructors (`block.extract_to_note`)** | — |
| **W1b** | W1 | Layout maker | `docs/free-form-css.md` §4, §8–§9 |
| **W2a** | Stage 0 | Base tokens, cascade layers, Live Preview height probe, theme loader, `@scope` / `[data-scope-id]` isolation | `docs/spikes/w2a-theme-loader.md` |
| **W2b** | W2a | Native window materials behind `--window-material` (`none`, `auto`, `vibrancy`, `mica`, `acrylic`) | Reduced-transparency fallback -> `none` |
| **W2c** | W2a, W1, W5 *(`data-style` needs W3)* | Free-form CSS file (`themes/free-form.css`, off per device) + style maker | `docs/free-form-css.md` §5–§9, §22–§23 |
| **W3** | Stage 3 expressions, W2a | Visual rules (`[[style]]`), `--rule-*` tokens, `style_tag` -> `data-style` (max 8 tags/item) | — |
| **W4** | W1 registry, Stage 2 patches, Stage 3 queries | Wasmtime sandbox (ABI v1, manifest v1, fresh `Store`, `32 MiB` / `5M` fuel / `250 ms` watchdog at `50 ms` epoch tick, `ResourceLimiter`, supervised ticker, `max_wasm_stack` guard), `command`/`importer`/`exporter`, `extensions-enabled.json`, read-only ontology host ops (`ontology.get_schemes`, `ontology.get_predicates`, `graph.traverse`) | Do **not** use default 1,000-slot `PoolingAllocationConfig` (RSS vs. ~2x CPU cliff); defer pooling until profiled; `wasmi` only for rare cold hooks |
| **W5** | Stage 2 patches, Stage 3 queries | `notes` CLI (`index`, `validate`, `query`, `patch`, `migrate`, `transfer`, `catalog`, `doctor`, `context`), **Migrations**, context slices (with `lens`), **Integrated Ontology O3** (`vocab/` packs surfacing in `[[` completion + optional lossy `rdf-1.1`/`turtle-1.1`/locally-cached `json-ld-1.1`/`csv-edges` export; SKOS lint opt-in only) | Refuses notes with unsaved draft (`note_has_unsaved_draft`); defers RDF 1.2 / JSON-LD 1.3 / SHACL 1.2 Rules |
| **W6** | Stage 4 sessions, W1, Stage 3 predicates | Spatial canvas (Canvas2D/DOM required, WebGPU optional; focus-only cards, `on_connect` write-back) | — |
| **W7** | Stage 4 sessions, undo | Opt-in Yrs CRDT logs, single-writer lease materializer, backoff (`250 ms`, `2x`, `30 s` cap, `+/-20%`), client-scoped Yrs `UndoManager` | Gated on dual-write reliability lessons |
| **W8** | Stage 2, Stage 3, W1, W2a | Encyclopedia Library (`L0–L4`, read-only works in `<app-data>/library/`, `ref:` citations linked seamlessly as `reference` entities, external to `backlink_count`/`in_degree_distinct`) | `docs/encyclopedia-library.md` |

---

## 9. Hardened SQLite Reference Schema (`docs/contracts/schema.sql`)

All `||` concatenation operators are intact and valid SQLite SQL. Includes the tightened `assertion_qualifiers` `CHECK` constraints so `catalog`/`pack` qualifiers keep `edge_id = NULL` and survive `relation_edges` rebuilds.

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

*Implementation notes:*
- Because SQLite's `json()` preserves object key order, canonicalize JSON object keys in Rust before writing list items into `properties.value_text`.
- On POSIX filesystems, `idx_files_path_fold` stays non-`UNIQUE` so case collisions index cleanly and emit a diagnostic; enforce `UNIQUE` in case-insensitive mode to match APFS/Windows defaults.

---

## 10. Four CI Gates & Subsystem-Grouped Test Plan (`fixtures/` & CI)

### Mandatory Release Gates (Block Merge on Failure)
1. **SQLite version & Cargo gate:** Assert runtime `SELECT sqlite_version() >= 3.54.1` (target `3.55.0`), reject `3.52.x` and `3.54.0`, and audit Cargo lockfiles for `libsqlite3-sys`, `rusqlite`, `sqlx-sqlite`, `matrix-sdk-sqlite`, and `sqlcipher-src` pins.
2. **Property-based SQLite oracle fuzzing:** Fuzz cycles, duplicate/storage conflicts, malformed JSON, mixed JSON types (`1`, `1.0`, `true`, `"1"`, `null`, objects), `NULL` lists, mixed `number`/`date` extremes, integers above `2^53`, cross-file `parent_id`, self-edges, `catalog` qualifier edge-rebuild survival, and list reordering above relations.
3. **Sync & eviction resilience fuzzing:** Inject `.sync-conflict-*`, `conflicted copy`, `ops-2.jsonl`, `.syncthing.*`, `~syncthing~`, 0-byte stubs, and APFS/Windows dataless placeholders into test vaults; verify startup never aborts and history never vanishes.
4. **Physical-device CJK IME gate:** Verify Pinyin/Hangul composition, blur-during-composition, Hangul toggle, and block-widget drag-selection flicker on physical WKWebView, WebKitGTK, and WebView2 builds before expanding block-replacement widgets.

### Subsystem Verification Matrix

| Subsystem | Required Verification |
| --- | --- |
| **Storage, SQLite & Sync** | Writer serialization; parallel parse determinism; atomic temp-file rebuild on `user_version` bump (stale `-wal`/`-shm` cleared, `drafts.sqlite` untouched); `PRAGMA foreign_keys = ON` on every connection; SQLite `>= 3.54.1` (`3.55.0` target); vault/remote paths refused; read-only fallback stays live; save during 10k-note index finishes before indexing ends; eviction never deletes; conflict copies skipped/flagged without aborting open; temp namespaces ignored. |
| **Identity, Catalog & Retirement** | Block IDs survive edits/renames/rebuilds; `|` rejected from `file_id`/`block_id`; 1-hop `block_aliases` flattening on `alias.add`; truncated segment halts cleanly (`sync incomplete`); deleted+recreated note keeps old app values orphaned; block app value mints ID; orphan reviews survive restart; interrupted rename converges identically at open vs. in-session; undo of first write emits `remove`; full retirement/pruning/returning-device suite per `docs/spec/device-retirement.md`. |
| **Offsets, Patching & Moves** | `SourceOffsetMap` round-trips LF/CRLF/lone CR/mixed/emoji/BOM; Comrak dialect fixtures (table `sourcepos`, same-line `$$...$$`, frontmatter wikilink lists); no-op patch byte-identical; messy YAML corpus (`yamlpath`+`yamlpatch` vs. `oneyaml`); stale rev rejects with 0 writes; property added before `^id` keeps anchor last; `Make portable` deterministic; block move & `extract_to_note` crash recovery + Finish/Dismiss. |
| **Properties, Schemas & Ontology** | Frontmatter/line/span/child qualifiers exact byte spans; heading-adjacent 0/1 blank line attaches; duplicate/storage/malformed/type conflicts surfaced honestly; `!unset` stops walk; `merge` modes match Section 9 oracles; `assertion_qualifiers` `CHECK` rejects non-null `edge_id` on `catalog`/`pack`; `catalog` qualifiers survive edge delete+re-insert; ordinal-shift reorder keeps Rust `assertion_key` stable; scope-level `note`/`block` facet composition; homonym labels in `[[` completion & insert/update cycle-guarded redirects; `sub_property_of`/`property_chain`/`disjoint_with`/`cycle_policy`; `cache_inferred_edges` deduplicated & matches `oracle_inferred_edges`; schema `formula` precedence & short-circuit. |
| **Queries, Lenses & Views** | Rejects SQL & enforces byte/AST/depth/10k-row limits; no UI formula text & view blocks use core ordinal; JS IPC preserves `value_int` above `2^53`; app-value write emits `query.delta` in same tick; caches match oracles; `in_degree_distinct`/`in_edge_count` exclude self-edges & virtual/inferred rows; `nearest()` skips seed defaults; `lens` filters schemes/qualifiers/inferred/`as_of`; field-scoped `[[` completion & candidate-own-key alias labels. |
| **Editor, Workbench & Styling** | Stage 4 physical-device spike passes per platform (incl. CJK IME); `@codemirror/view >= 6.28.5` leak check; `EditorView.atomicRanges`; live mirrors converge; WASM Comrak slice split rejected; cycle guard stops recursion; unified `Cmd+Z` across stores; deleting all layouts/keymap leaves fallback app; keymap `when` precedence & dual-matched `schema:` atoms; Live Preview line-height invariance; `--window-material` fallbacks; `style_tag` max 8 valid tags in `data-style`; `free-form.css` & makers pass `docs/free-form-css.md` §9 & §23. |
| **Extensions, CLI, Canvas, Collab & Library** | Wasmtime `Store` drops cleanly across 1,000 calls with bounded pool RSS & CPU measurement; `fixtures/extensions/catalog.json` passes; ontology host ops read-only; CLI exit codes `0`/`1`/`2`; `notes patch` refuses unsaved drafts; concurrent `notes patch` leaves 1 success + 1 exit `2` (no lock file); `notes context` byte-identical + uncut units + `lens`; optional RDF `1.1`/Turtle `1.1`/cached JSON-LD `1.1` export round-trips with zero HTTP fetches; canvas focus-only editing; Yrs convergence & backoff; W8 passes `docs/encyclopedia-library.md` §12. |

---

## 11. Shipped Defaults (`docs/contracts/defaults.toml`)

| Setting | Default | Override / Location |
| --- | --- | --- |
| SQLite version rule | `>= 3.54.1` (target `3.55.0`; `3.52.x` & `3.54.0` refused) | Hard startup & CI assertion |
| Index / drafts location | OS local non-roaming app-data dir (`drafts`: `synchronous=FULL`) | `sync.json` chosen folder |
| Catalog layout in sync folders | `1 file per event` (segments `500` / `1 MiB` only outside sync folders post-spike) | Internal + `catalog-sync.md` |
| Catalog checkpoint threshold | `1,000` events or `16 MiB` | Internal |
| `scope_ancestry` recursion guard | `128` max depth + `visited` cycle guard (`\|` disallowed in IDs) | `docs/contracts/schema.sql` |
| Transitive `max_depth` | `12` | `.notes-app/predicates.json` |
| Predicate `cycle_policy` | `warn` | `.notes-app/predicates.json` |
| Tree view `dir` / `depth` | `dir: "incoming"`, `depth: max_depth ?? 12` | Panel / view / block |
| Expression limits | `4,096 B`, `128` AST nodes, depth `16`, `4` nested filters, `10,000` scan rows | Hard core limits |
| Inspector collapse / hover preview | Collapse inherited `>5`; hover view block max `20` rows | Built-in UI rule |
| `@codemirror/view` minimum | `>= 6.28.5` (`EditContext` leak fix) | `package.json` |
| `LiveDoc` sync debounce | `150 ms` idle | Tuned in Stage 4 spike |
| `--window-material` | `none` | Theme `tokens` map |
| `free-form.css` / extensions | `off` per device | Device-local state |
| `style_tag` pattern & cap | `^[a-z][a-z0-9-]{0,31}$`, max `8` tags/item | `.notes-app/rules/*.toml` |
| WASM sandbox caps | `32 MiB` memory, `5M` fuel, `250 ms` watchdog (`50 ms` epoch tick), `1 MiB` payload/req/resp/res; pooling disabled or small explicit cap until profiled | Host runtime (manifest may lower) |
| Semantic Web export default | Optional lossy RDF `1.1` / Turtle `1.1` + locally cached JSON-LD `1.1` (no remote `@context` fetch) | CLI `--format` |
| Collaboration retry backoff | `250 ms` base, `2x` factor, `30 s` cap, `+/-20%` jitter | Internal (`W7`) |

---

## 12. Frozen Legacy `D#` Archive Map

`D#` IDs are permanently frozen at `D157`.

| New Home | Legacy IDs |
| --- | --- |
| **ADRs (`docs/adr/`)** | `D1–D9`, `D13`, `D14`, `D16`, `D17`, `D23–D25`, `D32–D34`, `D40–D42`, `D46`, `D52`, `D58`, `D62`, `D70`, `D76`, `D95`, `D98`, `D102`, `D104`, `D107`, `D108`, `D110`, `D113`, `D117`, `D123`, `D126–D128`, `D132`, `D134`, `D137`, `D147–D149`, `D151`, `D154–D157` |
| **Device Retirement (`docs/spec/device-retirement.md`)** | `D119`, `D138`, `D139`, `D152` |
| **Living Spec (`docs/spec/`)** | `D10–D12`, `D15`, `D18–D22`, `D26–D31`, `D35–D39`, `D43–D45`, `D47`, `D50`, `D53–D57`, `D59–D61`, `D63–D69`, `D71`, `D74–D75`, `D77–D80`, `D82–D85`, `D88–D91`, `D96–D97`, `D99–D101`, `D103`, `D116`, `D118`, `D120–D122`, `D124–D125`, `D135–D136`, `D143–D145`, `D150`, `D153` |
| **Fixture Catalogs (`fixtures/`)** | `D129–D131`, `D133`, `D140–D142`, `D146` *(plus contract fixtures for `D128`)* |
| **Spikes** | `D46` (`yaml-corpus.md`), `D51` (`catalog-sync.md`), `D102` (`w2a-theme-loader.md`) |
| **Merged / Retired Stubs** | `D48`/`D49`->`D47`, `D72`->`D52`, `D73`->`D33`, `D81`->`D80`, `D86`->`D78`, `D87`->`D63`, `D92`->`D96`, `D93`/`D94`->`D99`, `D105`/`D106`->`D107`, `D109`->`D42`, `D111`/`D112`->`D113`, `D114`/`D115`->`D116` |