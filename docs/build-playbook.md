# Build playbook

How to build the app, one small piece at a time. It tells you **what order**
to build things in, **how big** each piece is, **which part of the roadmap**
to read for it, and **how to know it is done**.

This playbook is guidance on order and size. It decides nothing. If it
disagrees with `docs/implementation-roadmap.md`, the roadmap wins; note the
disagreement in your report (D101). Read `docs/how-the-app-works.md` first once
it is in the repository; until then, read `AGENTS.md` and roadmap section 0.

---

## 1. The loop (for every slice)

A **slice** is the smallest change that is useful, testable, and
committable on its own. If you cannot describe the slice in one sentence, it
is too big. Split it.

1. **Orient.** Read your notes file. Run `git status`. Know what is
   already changed.
2. **Pick** the next slice from section 4 below (the first one not done).
3. **Read the rules** for it: the roadmap sections named in the slice. Read
   only those line ranges (`grep -n "^#"` for headings, `sed -n` for the
   range, `grep "D<number>"` for a decision). Do not read the whole file.
4. **Check approval.** Is every part of the slice in the roadmap as
   decided? Parts marked *proposed*, *deferred*, *spike-gated* or
   *optional* are not built. Parts the roadmap does not mention are not
   built; ask.
5. **Read the neighbors:** the files beside the one you will change, the
   types you will use, the tests beside them.
6. **Write the test first** when the slice has logic (Recipe R1). Watch it
   fail. Then write the code until it passes.
7. **Run the full check** (`node tools/work.mjs check`, not `--quick`). It
   must pass before you push. If it failed before your slice started, fixing
   that failure is the first slice.
8. **Run the thing.** Execute it, call it, open it. For UI, take a
   screenshot in each theme.
9. **Review your diff.** Only this slice. Nothing hardcoded. No secrets or
   stray files.
10. **Commit** (one concern, short imperative message), then update your
    notes.
11. **Branch and merge.** Each slice starts on a new branch from the latest
    `main`. Push it, open a pull request, and merge once CI is green. Never
    start a branch from another unmerged branch.

---

## 2. Recipes

### R1. Add a function to the core, with tests

Use for: parsing, extraction, validation, resolution, patching, anything in
`crates/core`.

1. Find the module that already deals with this area (search by a nearby
   word). Put new code beside it. If there is none, create a small module
   and register it the way its neighbors are registered.
2. Write down the function's **input, output, and error cases** in a
   comment or test name before writing the body. Prefer small pure
   functions (data in, data out) over code that reaches into global state.
3. Write tests first in the same crate, in the style of the tests nearby:
   - one normal case;
   - the cases the roadmap names for this feature (see its test group in
     section 10);
   - one failure case and one edge case (empty input, non-ASCII text, CRLF
     line endings, a BOM, a duplicate key, a missing file).
4. Use neutral names in fixtures: `item`, `entry`, `owner`, `status`,
   `group`; notes `Alpha`, `Bravo`.
5. Run `cargo test -p notes-core <name>` first, then the full check.
6. Return typed errors. Do not `unwrap()` on anything that comes from a
   file or from the user.

### R2. Add a Host API command, end to end

Use when the UI needs something from the core. Follow `AGENTS.md` ("Changing
the Host API"). In order:

1. Write the entry in `docs/editor-host-contract.md` first, with five
   parts: **name, input, output, errors, one guarantee**. Status:
   `proposed`. No test lists, no implementation detail.
2. Implement it in the core (R1), then expose it as a typed Tauri command
   in `app/src-tauri/`.
3. Add it to the host client in `app/src/host/`.
4. Regenerate the TypeScript bindings with the command in `AGENTS.md`
   (`cargo run -p notes-app --example export_host_bindings`). Never edit
   generated files by hand. Check no 64-bit integer came out as `bigint`.
5. Set the contract entry to `implemented`, in the same commit.
6. The UI side uses the client function in its own commit, from the diff.

If you may not edit those folders (see ownership in `AGENTS.md`), write an
inbox message instead and move on to something else.

### R3. Add or change a UI feature

Use for: `app/src/features/`.

1. The UI gets data only through `app/src/host/`. No `fetch` of files, no
   SQL, no formula text.
2. Build with SolidJS 1.x. A component reads signals/resources and renders;
   it does not decide anything about notes. If you are writing a loop that
   interprets a schema, stop: the core should return the answer.
3. Name things by role, not by data: "record panel", "field control", never
   "book card" or "status column".
4. Everything visible comes from tokens (R4). Everything clickable has a
   keyboard path and a focus style. Severity and state are never color
   alone.
5. Long lists use TanStack Virtual (only the visible rows plus a small
   overscan exist in the DOM).
6. Test with vitest: render the component with typed fake data from the
   generated types, and check what appears and what events it sends.
7. Run the app. Take screenshots in every theme and compare them with the
   design reference.

### R4. Add or use a design token

1. Look in `app/src/styles/tokens*.css`. Use an existing semantic token if
   it fits: `--surface-base`, `--surface-elevated`, `--surface-overlay`,
   `--border-subtle`, `--text-primary`, `--text-secondary`, `--accent`,
   `--accent-contrast`, `--focus-ring`, `--density-scale`.
2. If none fits, add a new semantic token (named for its job, not its
   color) with a value in every theme.
3. Use the token in a semantic CSS class with Tailwind's `@apply`. Never
   write a raw color, pixel size, or font in a component.
4. Style the editor through CSS custom properties, not by targeting
   CodeMirror's own class names.

### R5. Fixtures, sample vaults and "oracle" tests

- Keep one small **sample vault** in the test fixtures with neutral names:
  a note with frontmatter, a heading with a `key:: value` line, nested
  tasks, a block with `^anchor`, a link, an evicted-looking path. Reuse it.
- An **oracle test** compares a fast thing with a slow, obviously-correct
  thing. Example: a cache table must equal its reference view from
  Appendix A on the sample vault and on randomized edits.
- Test properties that must always hold: a no-op patch leaves the file
  byte-identical; undoing then redoing gives the same file; rebuilding the
  index gives the same answer as the live index.

### R6. Work out what is already done

Do this at the start of every stage and every session.

1. Search the code for the stage's key words (for example `catalog`,
   `fingerprint`, `SourceOffsetMap`, `effective`).
2. Run the tests. A feature with no test counts as *not done*.
3. Write a table in your notes: slice, status (done / partial / missing),
   evidence (file and test name).
4. Never trust a comment or a status line. Trust the code and the tests.

### R7. A check fails and you do not know why

1. Read the *first* error, not the last. Fix that one, then rerun.
2. Run only the failing test with output on.
3. Compare with a passing neighbor test. Differences are usually the bug.
4. If you have tried two real fixes, stop. Write down what you tried and
   what you saw, try a different approach, or ask one precise question.
5. Never delete or loosen a test to make the check pass.

### R8. You are not sure whether something is approved

Look it up by heading or by decision number. If it is marked *proposed*,
*deferred*, *spike-gated*, *optional*, or the roadmap is silent, **do not
build it**. Add a line to your report's questions and pick another slice.
Making a reasonable choice is fine for *small technical details* inside an
approved feature (record it); it is not fine for adding features.

### R10. Change a declared file format

A declared file is anything a person writes in `.notes-app/`, plus
`sync.json`. Its format is a contract. To change one: (1) record a decision
in the roadmap and update the section that describes the format; (2) update
its schema in `spec/schemas/` (D117); (3) update the Appendix B example;
(4) change the parser; (5) find every test and fixture that writes the file
with `git grep` on the file name and update them. Do all five in one commit,
and run the full check. Never change a format only in code.

### R9. Report

After each slice: what you built and where, what you ran and what passed,
what you assumed, what you could not verify, any question. Short and plain.
Never claim a check passed unless you ran it and saw it.

---

## 3. Order of work across the whole project

The roadmap's recommended order (adjustable):

```
Stage 0 baseline
  → Stage 1 app data, identity, transfer
  → Stage 2 metadata and safe editing        (Milestone 1 ends here)
  → Stage 3 queries/formulas   in parallel with   W2a tokens and layers
  → Stage 4 editor sessions   (starts with a spike; stop after the spike)
  → W1 workspace → W5 CLI → W2b themes/shell → W4 extensions → W3 styling
  → W6 canvas/graph → W7 collaboration                        (D116)
```

Declared-file schemas (D117) are written as soon as a format has a
reader: the slice below covers the files read today, and each later format
gets its schema in the slice that adds its reader.

W1's layout reader, fallback layout, pane host, docks, command registry and
palette can begin before Stage 4. Only panels that need an editor session
wait for it.

---

## 4. The slices

Each slice lists **Read** (roadmap sections), **Build** (what), and
**Done when** (what you can show). Numbers like D45 are decisions; look them
up in roadmap section 11. "Test group" names are headings in roadmap
section 10.

### Stage 0. Baseline (roadmap section 3)

**0.1 Audit.** *Read:* 1, 3. *Build:* nothing yet. Find where the writer
thread, parallel parsing, the read-only index connection and the virtualized
file tree live, and which tests cover them. Note which editor the app ships
today (D22). *Done when:* a table in your notes (Recipe R6).

**0.2 Writer thread tests.** *Build:* characterization tests: every index
write goes through one thread; two simultaneous submitters are serialized;
the read-only connection cannot write (an attempt fails). *Done when:* the
tests pass against the current code without changing behavior.

**0.3 Parallel parsing test.** *Build:* parse a fixture vault in parallel and
sequentially and compare results (ignoring order). *Done when:* equal.

**0.4 Virtualized tree test.** *Build:* with 10,000 synthetic rows, the DOM
holds only the visible rows plus overscan (a few dozen). *Done when:* the
count is bounded and does not grow with the row count.

**0.5 SQLite floor and settings (D45).** *Read:* 3. *Build:* at startup and
in CI, assert the linked SQLite with the component predicate
`(major == 3 && minor == 51 && patch >= 3) || (major == 3 && minor >= 53) || major > 3`;
refuse every other release, including the full 3.52 line. Test 3.51.2,
3.51.3, 3.51.4, 3.52.0, 3.52.1, 3.53.0, a later 3.x version, and 4.0.0.
Keep builds deterministic against `Cargo.lock`. Adopt newer supported bundled
patches with an explicit `cargo update -p libsqlite3-sys` (or `rusqlite`) change,
then verify it in CI. Do not fetch or float SQLite during a build.

Open connections with WAL, `synchronous = NORMAL`, `foreign_keys = ON`, a
`busy_timeout`, and a `journal_size_limit`; add the idle-time
`wal_checkpoint(TRUNCATE)`. Keep the measured 16,384-page writer
`cache_size` selected in `docs/spikes/index-cache-benchmark.md` (D45, D111).
Stage 2 benchmarks only need to evaluate the remaining unset pragmas:
`mmap_size`, `temp_store`, and `page_size`; validate the durable draft-store
profile as well. *Done when:* tests check the version predicate, each safe
pragma, the selected writer cache size, the untuned read-only connection, and
the draft-store profile.

**0.6 Where the index and drafts live (D50, D66).** *Build:* default to the
OS per-user local data directory. Refuse any index or draft path inside the
vault. Warn when the path is under a known sync root (best effort, never
claimed complete). If the location is unusable, offer a folder picker once
per session and remember the choice in `sync.json` (D61). *Done when:* tests
for refuse-inside-vault and the fallback order.

**0.7 Read-only vault (D66, D69).** *Build:* if no usable folder exists, the
vault opens read-only: the index is in memory, there is no writer thread, no
draft store, no catalog write, nothing is written into the vault, and a
banner says why. An in-process updater keeps the in-memory index current
from the watcher, does a full rescan on overflow, and a Refresh action
forces a rescan. *Done when:* test group "Transfer and safety" read-only
items pass.

**0.8 Commit the baseline.**

### Stage 1. App data, identity, transfer (roadmap section 4)

Build in this order. Stage 1 does **not** depend on the catalog sync spike:
write one immutable file per event until the spike ledger is full (D40).

**1.1 Vault identity (D67, D77).** *Read:* 4.1. *Build:* `vault.json` with a
random `vault_id`, minted on first open of a writable vault. Per-vault
device-local store folder named by that ID. If the file is invalid or cannot
be written: open read-only under an in-memory ID, never overwrite the bad
file, and provide "Back up and recreate". *Done when:* the D77 tests pass.

**1.2 Device state.** *Build:* `device.json` (device ID, `last_sequence`,
`local_counter`) outside the vault; a device ID is made once per vault ID.
*Done when:* two vault IDs get two device IDs.

**1.3 Catalog events: write and read.** *Read:* 4.2. *Build:* the event
record (`format_version, device_id, sequence, lamport, kind, entity,
payload, line_hash`; `line_hash` is BLAKE3 of the other fields), the kinds
list, an atomic create of one immutable file per event, and a reader that
applies only the **contiguous sequence prefix** of each device. A gap or a
bad `line_hash` shows "sync incomplete" and is retried; the reader never
repairs or skips. Local event creation is serialized by the per-vault writer
lock. Read both layouts (one file per event, and segments) through one reader. *Done when:* tests for hash mismatch, a gap, and out-of-order files, and an equivalence test: the same events stored as one file per event and as segments give the same state, conflicts, and "sync incomplete" behavior (D40).

**1.4 Device lifecycle.** *Read:* 4.2, 4.4. *Build:* `device.register`,
`device.retire`, restore detection (catalog holds this device's events above
local `last_sequence` → register a new device ID, retire the old one).
*Done when:* a restored-from-backup fixture gets a new ID.

**1.5 Fingerprints and generated block IDs (D4).** *Read:* 4.5. *Build:* a
fingerprint function (note path, normalized heading path, Comrak node kind,
normalized content hash, occurrence rank among identical fingerprints;
text normalized to LF and NFC; authored anchors excluded). Mint IDs
`(device_id, local_counter)` through `identity.mint`. Project them into the
`blocks` table. *Done when:* test group "Identity and catalog": the same
fingerprint after unrelated line shifts, duplicates, ID uniqueness across
two devices.

**1.6 Aliases and reconciliation.** *Build:* `alias.add`, transitive
closure, `identity.transition` events, the "ambiguous → keep separate and
report" rule, and external-edit reconciliation by exact fingerprint with
orphan reporting (the app never guesses). Probable external moves are
**offered for confirmation**, never healed automatically (D19). *Done
when:* tests for ambiguity, orphaning, and transitive aliases.

**1.7 App-only property values (4.3).** *Build:* `property.set` events keyed
by `(entity_id, key)`, `app_revision` = the head event IDs for that pair,
conflict on mismatch, concurrent heads all kept, current value = greatest
`(lamport, device_id)`, `property.resolve` citing every head. *Done when:*
tests for two concurrent heads and a resolve.

**1.8 Watching and write tokens.** *Read:* 4.7. *Build:* the explicit watch
list under `.notes-app/`; write tokens `(path, content hash)` so the app's
own writes are not treated as outside edits; evicted-file handling
(metadata-only first pass, check the platform's not-downloaded flag, bounded
concurrency, a visible "downloading" state, a timeout into a diagnostic;
unavailable is not empty and not deleted); conflict-copy flagging (name
match **and** the original exists **and** content differs; never auto
delete or merge). *Done when:* test group "Transfer and safety" sync-state
items pass.

**1.9 Checkpoints and pruning.** *Read:* 4.4. *Build:* checkpoint after 1,000
events or 16 MiB; contents; ordering by vector-clock dominance; a returning
device loads the newest checkpoint first; prune only after every registered,
non-retired device has `device.ack`. *Done when:* tests including an
incomparable-checkpoints case.

**1.10 Import, export, backup.** *Read:* 4.6. *Build:* import (source opened
read-only, BLAKE3 verify each copy, preserve `.obsidian` and unknown files
byte-for-byte, never follow symlinks, never overwrite: add a suffix), the
final report (copied, skipped with reason, renamed, mismatched); Obsidian
export (Markdown and authored anchors only); workspace backup with options
and a BLAKE3 manifest, optional drafts item **off by default**. *Done when:*
the source is unchanged after import, and an injected corruption is caught.

**1.11 Spike ledger skeleton.** *Read:* 4.2. *Build:* create
`docs/spikes/catalog-sync.md` with the provider × OS × scenario matrix, every
cell `not run`. You cannot run provider tests yourself; stop and report that
a human must fill it in. Do not promote D40.

### Stage 2. Metadata and revision-checked editing (roadmap section 5)

**2.1 Extraction.** *Read:* 5.1 (first part). *Build:* the scope tree (file
root plus blocks; headings nest by level; a paragraph of only `key:: value`
lines right after a heading attaches to it, D11), the single `properties`
table (Appendix A), origins (`frontmatter`, `line`, `span`, `catalog`),
value types, UTF-8 byte spans. Duplicate keys in one scope: a diagnostic,
rows marked conflict, no effective value, and inheritance is blocked (D12).
*Done when:* test group "Metadata and schema" extraction items.

**2.2 Effective values.** *Read:* 5.1. *Build:* walk from the block up
`parent_id` to the file root, nearest wins; `merge` strategies (`override`, `union`, `intersect`, `min`, `max`; `nearest` is not a mode name, D103). A conflicted scope contributes nothing to a combining mode, and dates compare as ISO 8601 text. Appendix A has a view for each mode, so test against it; the `!unset` sentinel (YAML: the quoted
string `"!unset"`); the response carries value, type, source, depth,
origin, `axis`, diagnostics. Structural axis only (D27). *Done when:* the
inheritance tests, including the cases in roadmap 5.1 "Properties in depth".

**2.3 Task statuses (D15, D53).** *Build:* read `.notes-app/tasks.json`;
fallback when absent: `x` or `X` complete, anything else open. *Done when:*
tests for declared, absent, and undeclared characters.

**2.4 Schemas.** *Read:* 5.2, Appendix B. *Build:* load and validate schema
files (JSON Schema 2020-12 subset with `x-notes`), `match` selectors (D59),
matching order (D10), `extends` with cycle rejection, versions
(`schema.version` events, immutable blobs under `.versions/`), concurrent
heads rule, diagnostics with spans. **Shapes, transitions, formulas and
`inherit_from` other than `structural` are parsed but not evaluated here**:
shapes and guards need the Stage 3 grammar (D27, 5.2 "Staging"). *Done
when:* test group "Metadata and schema" schema items.

**2.5 `SourceOffsetMap`.** *Read:* 5.4. *Build first, before any patching.*
Mixed LF/CRLF/CR, a BOM, reject offsets inside a character or inside a CRLF
pair, invalid UTF-8 opens read-only. Immutable per revision. *Done when:*
test group "Offsets and patching".

**2.6 YAML writer decision (D46).** *Read:* 5.5. *Build:* a corpus test, then
pick the approach: a no-op patch and a value patch must preserve comments,
blank lines, quoting, flow style, key order, anchors and aliases, and custom
tags. Record the choice. *Done when:* the corpus passes with the chosen
approach.

**2.7 Lossless patch.** *Read:* 5.5. *Build:* `property.value`,
`property.add`, `property.remove`, `task.toggle`; replace only the value
bytes; refuse to rewrite if formatting is unsafe; revision check; atomic
temp-file replace; write token. *Done when:* a no-op patch is byte-identical
and a stale revision gives a conflict.

**2.8 Host API for properties.** *Build with Recipe R2:* read effective
properties; read schema info; patch a property. Events for saves.

**2.9 Inspector (the `record` panel).** *Read:* 5.3, D43, D78, D82, D83.
*Build (UI, Recipe R3):* a fixed three-panel fallback (editor, file tree,
record panel that follows focus); typed controls (enum, date, number,
rating, list, link selector); direct values first, inherited and derived
values in a collapsed group once there are more than five with a source
pill and an "override here" action; one "Add property" control for optional
unset fields; empty slots for required and `prompt` fields (interface
only, nothing written); scope breadcrumb. Controls on a note with unsaved
editor text are disabled with "Save first". *Done when:* UI tests for tiers,
empty slots, tab order.

**2.10 Storage authority and move value (D32, D52, D62, D70).** *Read:* 5.1.
*Build:* field in both stores is a reported conflict; move value, promote
and demote share one journaled path (write destination, verify, retire
source); a move into a scope that already has the key is rejected; a
cross-note request is rejected with `cross_note_move`; two unrepresentable
placements are diagnostics.

**2.11 Make portable and block moves (5.6, 5.7).** *Build:* deterministic
8-character anchor from BLAKE3 of the fingerprint (base32 `a-z2-7`),
collision counter, placement rules, the commit protocol and recovery; then
the move with the journal (roadmap 5.7). *Done when:* a crash
injected at every journal step loses nothing.

*(Migrations 5.8 and constructors 5.9 are built later, in W5 and W1.)*

### Stage 3. Typed queries, formulas, relations (roadmap section 6)

**3.1 Expression parser and checker.** *Read:* 6 (grammar, limits, null
rules). *Build:* the bounded grammar with the limits (4,096 bytes, 128 AST
nodes, depth 16, four nested collection filters), type checking, `null`
propagation, compile-time errors for unavailable names (D55). Start with
literals, `property()`, arithmetic, comparisons, booleans, `min`, `max`,
`coalesce`, lazy `if`. *Done when:* test group "Formulas".

**3.2 Compile to parameterized SQLite.** *Build:* compile expressions to SQL
over the derived views. **Never** run schema-provided SQL; the UI never
sends SQL. *Done when:* a compiled formula equals a hand-evaluated result on
the sample vault.

**3.3 Index caches (D42).** *Build:* `block_ancestry`, `effective_properties`
and an FTS5 table, maintained by the writer thread in the same transaction
as the parse. Keep the Appendix A views as the oracle and test each cache against its view, on the sample vault and on random edits, with at least two different predicate keys (D104). Closure and relation edges have views in Appendix A. The FTS5 table and the schema-match table use code oracles: a plain text scan, and the selector evaluator run over the fixture.

**3.4 Predicates.** *Read:* 6.1, D104. *Build:* `predicates.json`, edges, promoted links with their origin, closure tables bounded by `max_depth`, diagnostics. Build the promoted-edge oracle in this slice: an evaluator over the fixture that shares no code with the indexer. Then add promoted edges to the edge view's tests.

**3.5 Collections, metrics, `nearest`.** *Build:* `structural_children`,
`incoming(p)`, `outgoing(p)`, `ancestors`, `descendants`, `related`, `any`,
`all`, `backlink_count`, `in_degree`, `task_progress`, `diagnostic_count`,
`nearest` (D60, D71), cycle detection.

**3.6 Shapes and transition guards (D33, D95).** Evaluate with the grammar.

**3.7 Derivation rules (6.2).**

**3.8 Saved views and live queries (6.3).** Typed filters and formula IDs in,
row deltas out. Intrinsic fields `name`, `path`, `modified` (D96, D97).

**3.9 Link disambiguation (6.4).**

**3.10 Benchmarks (D58).** Record, do not set targets.

### Stage 4. Sessions, live mirrors, Live Preview (roadmap section 7)

**4.0 The spike is a gate (7.1).** Build the prototype only: two views of one
note, one block slice, one nested embed, the slice-split check. Measure what 7.1 lists and write down the result for each criterion and each platform (macOS, Windows, Linux), including the separate decoration and IME items. Each cell is `pass`, `fail`, `partial`, or `not run`. A simulated IME composition is `partial`. Report "Stage 4 done" only for the platforms whose cells all pass (D107). Continue only if
every criterion is met. If any fails, **stop and report** which one, with the
numbers, and do not build 4.1 and after.

After the gate: 4.1 sessions and `LiveDoc` (7.2, D44) → 4.2 Live Preview
decorations (7.5, D6, D23 decorations part) → 4.3 mirrors and block embeds (7.3) → 4.4 cycles
(7.4) → 4.5 external changes and the three-way compare (7.6) → 4.6 undo across
stores (7.6, D98).

### W2a. Tokens and layers (roadmap W2)

Two slices. The probe must have results before any editor panel is styled.

**W2a.1 Cascade and tokens.** *Read:* W2a. *Build:* declare `@layer reset,
tokens, shell, editor, plugin, user-override;` once, first. Define the
semantic tokens at `:root`. Make theme and density switching one attribute on
`:root`. *Done when:* a user-override rule beats a core rule with no
`!important`, and every token resolves in light and dark.

**W2a.2 Editor styling probe (D102).** *Read:* W2a "Editor styling probe",
D23, D102. *Build:* a small page, outside the app's feature code, with a real
CodeMirror `EditorView`, the layer declaration, and the tokens. Test the five
criteria in the roadmap and write each result into
`docs/spikes/editor-styling.md` as a table: criterion by webview, each cell
`not run`, `pass`, or `fail` with a one-line note. Record what you see, not
what you expect, and leave a webview you did not try as `not run`. *Done
when:* every criterion has a result in at least one target webview and none is
`fail`. If one fails, stop and report the criterion and what you observed.
Do not work around it by styling CodeMirror's built-in classes. *Do not:*
start Stage 3 UI work or style an editor panel before this is done.

### Schemas for declared files (D117)

**S.1 Schemas and the example check.** *Read:* section 9 "File format
schemas", Appendix B, D112, D117. *Build:* `spec/schemas/<name>.schema.json`
for each declared file that has a reader today, starting with the keymap
(D112) and layouts (D81), and a test that validates every Appendix B example
and every fixture of that kind against its schema. *Done when:* the test
passes, and changing one field name in the keymap example makes it fail.

### W1. Workspace and interactions (roadmap W1)

The keymap follows the keymap file contract (D112). The focus rule (D105) and the layout write timing (D106) are decided; build to them. Layout switch rules (`when`) are not decided, so do not build them.

W1 already has a numbered **Build order** (13 steps). Follow it. Read
"Layouts in depth" before step 1, and the "Layout file contract (D81)"
before writing the reader. Anything unreadable becomes a **placeholder
panel** with a diagnostic; one bad node never breaks the window.

### W5 and later

Each workstream below has one slice per step of its roadmap **Build
order**, in that order. *Read* for every slice: the workstream's
**Purpose**, **Depends on**, **Not in scope** and **Failure modes**, plus
the decisions named. *Done when* for every slice: the roadmap's **Tests**
for that step pass, its **Failure modes** that apply have a test, and the
full check is green. A step that is too big for one sentence is split in
your notes before you build it.

**W5. CLI and headless tools.** W5.1 read-only typed queries over the
read-only connection. W5.2 local IPC and the app-running delegation path.
W5.3 the app-closed path with the per-vault lock. W5.4 safe single-note
edits. W5.5 bulk edits, atomic per note. W5.6 `notes migrate` plan and apply
(5.8). W5.7 context slices. W5.8 the optional MCP server, off by default.
*Done when* (W5.3): the app and CLI cannot create competing writers.

**W2b. Themes, scopes and native shell.** W2b.1 token file loader with
validation and contrast checking (D24). W2b.2 palette synthesis. W2b.3 pane
roots, scope generation and the transclusion boundary. W2b.4 the
no-`@scope` fallback compiler. W2b.5 theme bindings (D113); no `theme`
property. W2b.6 theme studio. W2b.7 native shell adapters behind the
platform trait. W2b.8 translucency as token defaults with opaque fallbacks
(D115).

**W4. Extension runtime and slots.** W4.1 manifest schema. W4.2
default-deny capabilities with the approval prompt and stored grants. W4.3
engine, module cache, per-plugin store and limits (D49). W4.4 host API, one
capability per slice, each with a timeout. W4.5 typed message channel.
W4.6 slot host and the vetted primitives. W4.7 lifecycle with grants revoked
on removal. W4.8 misbehavior tests for each limit.

**W3. Semantic styling and morphing.** W3.1 rule file loader and ordering.
W3.2 evaluation with live-query deltas and the midnight refresh. W3.3
attribute injection. W3.4 the shared attribute-to-style table (with W6).
W3.5 morph bindings (D114) and the first morph kind; no `view` property.
W3.6 morph editing through the shared session. W3.7 show-source toggle and
the unknown-kind fallback.

**W6. Canvas, graph and whiteboard.** W6.1 renderer spike (stop and report
results). W6.2 local neighborhood graph. W6.3 selection and navigation to
canonical notes and blocks. W6.4 level-of-detail thresholds as tokens. W6.5
W3 attribute styling on nodes. W6.6 floating editor on a session. W6.7
whiteboard canvas and its storage format (schema per R10). W6.8 WebGPU with
the WebGL fallback.

**W7. Collaboration.** W7.1 the spike on recorded edit traces (stop and
report). W7.2 append-only update logs. W7.3 remote updates applied to
sessions: waits for decision D108 (undo in collaboration mode), so stop
there and report. W7.4 materialization with markers and quiescence. W7.5
checkpoints and acknowledged pruning. W7.6 block identity across remote
updates. W7.7 unmarked external edits through three-way compare. W7.8 the
optional peer mode.

---

## 5. Definition of done (every slice)

- The slice does only what it says, and only what the roadmap approves.
- Tests exist for the normal case, the roadmap's named cases, one failure
  and one edge case.
- The full check passes, and CI is green on the pull request.
- You ran it and looked at it. UI: screenshots in every theme.
- No hardcoded names, no raw colors, no offset arithmetic outside the
  helper, no SQL or formula text from the UI, no secrets, no stray files.
- Committed alone, with a short imperative message.
- Notes and report updated.