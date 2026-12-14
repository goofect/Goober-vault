# Build playbook

How to build the app, one small piece at a time. It tells you **what order**
to build things in, **how big** each piece is, **which part of the roadmap**
to read for it, and **how to know it is done**.

This playbook is guidance on order and size. It decides nothing. If it
disagrees with `docs/implementation-roadmap.md`, the roadmap wins; note the
disagreement in your report. Read `docs/how-the-app-works.md` first.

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
7. **Run the check.** It must pass, or fail only what already failed at
   the start.
8. **Run the thing.** Execute it, call it, open it. For UI, take a
   screenshot in each theme.
9. **Review your diff.** Only this slice. Nothing hardcoded. No secrets or
   stray files.
10. **Commit** (one concern, short imperative message), then update your
    notes.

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
  → W1 workspace → W5 CLI → W4 extensions → W3 styling → W2b themes/shell
  → W6 canvas/graph → W7 collaboration
  (W2c free-form CSS and W1b layout maker: after W2a, W1 and W5)
```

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

**0.5 SQLite version rule and settings (D45).** *Read:* 3. *Build:* at startup and
in CI, assert the linked SQLite is 3.51.3 or a later 3.51 patch, or 3.53.0 and later, and refuse everything else, including every 3.52 release. Compare major, minor, and patch numbers, not one threshold, and test 3.51.2, 3.51.3, 3.51.4, 3.52.0, 3.52.1, 3.53.0 and a later 3.x version. Open connections with WAL,
`synchronous = NORMAL`, `foreign_keys = ON`, a `busy_timeout`, and a
`journal_size_limit`; add the idle-time `wal_checkpoint(TRUNCATE)`. Do not
set `mmap_size`, `temp_store`, `cache_size`, or `page_size` yet. *Done
when:* tests check each pragma and the refusal.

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
inheritance tests (including 8.1 of the guide).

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
the six-step move with the journal (guide 8.3). *Done when:* a crash
injected at every journal step loses nothing.

*(Migrations 5.8 and constructors 5.9 are built later, in W5 and W1.)*

### Stage 3. Typed queries, formulas, relations (roadmap section 6)

**3.1 Expression parser and checker.** *Read:* 6 (grammar, limits, null
rules). *Build:* the bounded grammar with the limits (4,096 bytes, 128 AST
nodes, depth 16, four nested collection filters), type checking, `null`
propagation, compile-time errors for unavailable names (D55). Start with
literals, `property()`, arithmetic, comparisons, booleans, `min`, `max`,
`coalesce`, lazy `if`. *Done when:* test group "Formulas".

**3.2 Evaluate expressions (D3, D137).** *Build:* evaluate expressions in Rust over rows from typed queries. A filter may be pushed down to SQL as an optimization, and a pushed-down filter must equal the Rust result on randomized tests. **Never** run schema-provided SQL; the UI sends neither SQL nor formula text (D132). *Done when:* an evaluated formula equals a hand-evaluated result on the sample vault.

**3.3 Index caches (D42, D126).** *Build:* `cache_block_ancestry`, `cache_effective_properties` and the FTS5 table `note_fts`, maintained by the writer thread in the same transaction as the parse. Every cache table carries the `cache_` prefix, so it never shares a name with an Appendix A view. Test `cache_block_ancestry` against the `scope_ancestry` view and `cache_effective_properties` against the `effective_properties` view, on the sample vault and on random edits, with at least two different predicate keys. `note_fts` uses the code oracle `oracle_note_fts` (D104). *Done when:* each cache equals its oracle after every random edit.

**3.4 Predicates.** *Read:* 6.1, D104, D126. *Build:* `predicates.json`, edges, promoted links with their origin, `cache_relation_closure` and `cache_promoted_edges` bounded by `max_depth`, diagnostics. Build the two code oracles in this slice, `oracle_relation_closure` and `oracle_promoted_edges`, as evaluators over the fixture that share no code with the indexer. Then add promoted edges to the edge view's tests.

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

### W3. Visual rules (roadmap W3)

The roadmap's W3 build order is the slice list. Add this one with step 3, the emitter.

**W3.1 Style tag (D155).** *Read:* W3 "Spec" and "Evaluation and precedence", D155. *Build:* the `style_tag` token takes a name or an array of names matching `^[a-z][a-z0-9-]{0,31}$`. Tags accumulate across matching rules (the other tokens override), duplicates drop, order is match order, and an item keeps at most 8. A bad name or a ninth tag is ignored with a warning on the rule file (file and line), and the rest of the rule still applies. The renderer writes `data-style="a b"` on the item's root element and writes nothing when there are no tags. *Done when:* tests cover accumulation, the pattern, the cap, and the absent attribute.

### W2b. Window materials (roadmap W2)

**W2b.1 Window material token (D154).** *Read:* W2b "Native shell", D113,
D154. *Build:* the shell reads `--window-material` from the active theme,
including a device-local binding override, and applies the material only to
chrome surfaces. The values are `none` (default), `auto`, `vibrancy`, `mica`,
and `acrylic`. A material the OS lacks, OS reduced transparency, or an unknown
value gives `none`, and an unknown value adds an info diagnostic on the theme
file. Visual rules and extensions cannot set it, and the token has no CSS
effect. *Done when:* a test per value on each platform you can run, plus the
unavailable, unknown, and reduced-transparency cases, passes. A platform you
did not run stays `not run` (D107).

### W2c. Free-form CSS and the style maker (roadmap W2, D156)

Read `docs/free-form-css.md` in full before the first slice. Ship no CSS, no preset, and no starter file.

**W2c.1 Hooks and protected rules.** *Read:* sections 13 and 18. *Build:* the hook attributes on the right elements (`data-style` comes from W3.1) and the protected rules in layers before `user-override`. *Done when:* a test per hook, and a test that an `!important` rule in a later layer loses to each protected rule.

**W2c.2 Stylesheet reader.** *Read:* sections 12, 14, 15, 20. *Build:* a core function that parses the file with a maintained Rust CSS parser (record the choice in `docs/development.md`), applies the allow rules and the limit, and returns serialized text plus diagnostics. *Done when:* a test per blocked at-rule and address form, the escaped and `var()` forms included, and a rule that does not parse drops alone.

**W2c.3 Switch, loading, and reload.** *Read:* sections 10 to 12. *Build:* `free-form-css.json` outside the vault, the wrapped constructed stylesheet, live reload, the `font-src` policy, the palette commands, and the diagnostics. *Done when:* a missing or off switch applies nothing, and a failed reload keeps the previous stylesheet.

**W2c.4 Height check and recovery.** *Read:* sections 16 and 17. *Build:* the probe on each load, `--safe`, and the boot guard. *Done when:* the tests for them in section 23 pass. A platform you did not run stays `not run` (D107).

**W2c.5 CLI.** *Read:* section 19. *Build:* `notes css status`, `enable`, `disable`, `check`. *Done when:* each has an exit code test and stable `--json` output.

**W2c.6 Style maker, tokens and marked blocks.** *Read:* sections 3, 5, 6. *Build:* the block reader and writer in the core, then the sheet with its target picker and controls. *Done when:* the block and text-preservation tests in section 9 pass.

**W2c.7 Style maker, leaving and undo.** *Read:* sections 7 and 8. *Build:* Show CSS, Edit as CSS, Hand to the style maker, undo and redo, the concurrent-edit check, and the commands. *Done when:* the rest of the style maker tests in section 9 pass.

### W1b. Layout maker (roadmap W1, D156)

Read `docs/free-form-css.md` sections 3, 4, 8, and 9.

**W1b.1 Layout edits.** *Build:* a pure core function per edit in section 4's closed list, using the layout reader to check the result and writing the explicit panel ID before a move (D124). *Done when:* the layout edit tests in section 9 pass.

**W1b.2 Layout maker sheet.** *Build:* the outline, the commands, dragging, save current sizes, undo and redo, and the concurrent-edit check. *Done when:* every action is a registered command and runs from the keyboard.

### Workstreams W1 to W7 (roadmap section 8)

The numbered **Build order** of each workstream is its slice list: step n of W4 is slice W4.n. Before the first step, read the workstream's **In plain words**, **Depends on**, **Not in scope**, and **Build order**, write the slice list in your notes, and show it in your report. The table at the start of roadmap section 8 says what each workstream starts after. If something **Depends on** names is not built, stop and report it. Slices for W4 are written out below because its decisions are new. The others follow the same rule.

**W1 (roadmap W1).** Six steps, W1.1 to W1.6. Read W1 in full and Appendix B `workbench.json` before step 1. Anything unreadable becomes a **placeholder panel** with a diagnostic; one bad node never breaks the window. Decided, so build to it: panel kinds and descriptors (D124, D125), the fallback layout (D83, D89), `follow_focus` (D88), and the keymap `when` grammar and precedence (D120). Not specified, so do not build it: automatic layout switching.

**W5.** Five steps. `notes context` is the last one (D127); it is read-only and prints identical bytes on repeated runs. `max_chars` cuts block by block, keeps the start note's header, and fails with `context_limit_too_small` when that does not fit.

**W7.** Step 5, undo coordination, follows D108, which is decided. W7 is last in the order (D116).

### W4. Safe WASM extensions (roadmap W4)

Five slices, W4.1 to W4.5, matching the five steps of the roadmap's W4 Build order. The manifest and calling convention are decision D128; the sandbox limits are D123. Do not build custom view renderers or any extension UI: they are reserved (D128).

**W4.1 Manifest parser and fixture catalog (D128).** *Read:* W4 "Manifest", "Diagnostics", "Fixture catalog", D128, and the Appendix B `example-ext` manifest. *Build:* the manifest parser and the `extension.*` load diagnostics, with no Wasmtime. Create `fixtures/extensions/` in the parser crate's test tree with `catalog.json` and the manifest-only cases from the roadmap's table. A case that needs a module commits `module.wat` only, never a binary. *Done when:* one test walks `catalog.json` and every manifest-only case reports its expected code; a case folder missing from the catalog fails the test; the Appendix B manifest loads clean.

**W4.2 Runtime wrapper (D123, D128).** *Read:* W4 "Calling convention", "Sandbox isolation (D123)". *Build:* the Wasmtime wrapper. Fuel is on. Each invocation gets a fresh `Store` with the memory cap, fuel cap, and wall-clock watchdog (a manifest may only lower them), and the `Store` is dropped afterwards. Check the module: it exports `memory`, `alloc`, and each declared entrypoint with the right signature, and imports nothing but `notes_host.request`. Write the payload, call the export, unpack the packed result, enforce the 1 MiB caps, and report `extension.bad_result`. Stub `notes_host.request` to return an error response. Add the catalog cases `wasi-import`, `unknown-import`, `missing-export`, `memory-above-cap`, and `runaway-loop`. *Done when:* those cases pass, 1,000 invocations show no memory growth, and a runaway module ends with `extension.fuel` while the UI thread stays responsive.

**W4.3 Host requests and capability gates (D128).** *Read:* W4 "Host requests" and the capability table. *Build:* `note.read` and `query.run`. Check the manifest's capabilities before each request runs. A denied or malformed request returns the error response and records `extension.capability_denied` or `extension.bad_request`; it never traps. `query.run` takes a typed view spec and never SQL. Add the catalog case `read-without-capability`. *Done when:* a module without `read_notes` is denied on `note.read`, one with it reads a note from the sample vault, a `query.run` spec carrying SQL text is rejected, and the new case passes.

**W4.4 Entrypoint kinds (D128).** *Read:* W4 "Payload and result by kind", the W1 command registry and `when` grammar (D120), `5.5`, `4.6`. *Build:* `command` (register as `ext.<id>.<name>`, show returned patches for confirmation, run them only through `note.patch`), `importer` (path rules, a confirmation list, the `4.6` collision rule), and `exporter` (a folder the user picks, never the vault). *Done when:* there is one test per kind; a stale `expected_rev` becomes a conflict; `patches` without `propose_patches` is denied; an importer path into `.notes-app/` is `extension.bad_result`.

**W4.5 Enable state and misbehavior tests (D128).** *Read:* W4 "Enable state" and "Diagnostics". *Build:* `extensions-enabled.json` in the per-vault app-data folder, empty by default; commands vanish when an extension is disabled or removed; every `extension.*` diagnostic shows in the `diagnostics` panel against the extension's ID. *Done when:* a vault that arrives with an extension never runs it until the user enables it on this device; disabling drops its commands at once; one test per limit (fuel, memory, wall clock) and per capability denial.

### Fix slices (reported gaps, roadmap D129 to D153)

Do these in order. Each is its own commit. They fix behavior the roadmap already decided, so none needs a question. F1 comes first because the later fixes are checked by its tests.

**F1 Missing tests.** *Read:* section 10, D32, D42, D104. *Build:* randomized edit parity for the caches (D42), `oracle_relation_closure` and `oracle_promoted_edges` (D104), and the cross-store conflict test (D32). Write each test, watch it fail on a planted fault, then pass. *Done when:* each cache equals its oracle after every random edit, and a planted fault in each is caught.

**F2 Catalog integrity.** *Read:* 4.4, D138, D139, D141. *Build:* checkpoints list the retirements they applied and are rejected without one the vault records (D138); pruning only under a checkpoint that dominates the others and lists every retirement (D138, D139); block locations recomputed by replay when incomparable checkpoints merge (D139); an interrupted rename finishes at open with the same transitions as in a session (D141). *Done when:* a test for each rule passes, including a rename interrupted at every journal step.

**F3 Identity.** *Read:* 4.5, 5.5, 5.7, D129, D130, D131, D142. *Build:* delete-then-recreate is a new note and the old values stay with the orphan (D129); a rename onto a taken path is refused in planning (D129); app-only block values need a minted ID (D130); Finish and Dismiss for an incomplete move (D131); property insertion before a trailing `^id` (D142). *Done when:* one test per decision.

**F4 Requests, views, metrics.** *Read:* 6, 6.3, D132, D133, D134, D136, D145, D146. *Build:* panels and view blocks requested by ID and the core's ordinal, with no formula text from the renderer (D132); an app-value write refreshes live views (D133); a row-level limit gives a `null` cell and a view-level limit fails the view (D134); `in_degree` counts stored edges only (D136); `nearest()` reports skipped notes (D145); decorations rebuilt by range (D146). *Done when:* one test per decision, and a search of the renderer finds no formula text in any request.

**F5 After the roadmap revision is committed.** The agent builds the committed roadmap. A roadmap draft with uncommitted changes is not approval: report what differs and wait. Once the person commits the revision, add one slice per difference, in this order: merge modes in `cache_effective_properties` and its Appendix A view, with a parity test (D103); the `cache_` rename (D126); the `when` grammar and `schema:` atom (D120, D135); `--rule-<token>` variables and theme bindings (D113, D137); view sort and migration operations as the revision words them (6.3, 5.8); `rules` kept in saved views (D137). Context slices (D127) come last and are optional.

**F6 Gaps in the interface.** *Read:* W1, W2a, D83, D124, D140, D143, D144. *Build:* the W2a theme layer; the fallback layout as D83 and D124 say; review rows with Confirm and Dismiss in the `diagnostics` panel (D140); the link-slot picker and "Set value" (D143); the `on_connect` domain and range confirmation (D144). *Done when:* one test or screenshot per item.

**F7 Second round.** *Read:* 4.3, 6.4, 7.3, W5, W6, D7, D147 to D151. *Build:* the catalog gets `remove` beside `unset`, and undo of a first write appends `remove` (D147); `notes patch` and every CLI write refuse a note with a draft in `drafts.sqlite`, opened read-only, and the lock file is deleted from the code, `notes patch` exits `1` with `note_has_unsaved_draft`, and a stale `--rev` exits `2` (D148); writers are kept apart by the OS note lock and the `device.json` counter lock, never by the index writer lock (D151); a save never waits for indexing, and the large-vault test proves it (D149); `[[` completion ranks by the field's `disambiguate_by` keys when it has a field, and alias labels list the candidate's own keys (D150); a canvas card mounts an editor only on focus (D7). *Done when:* one test per decision.

**F8 Third round.** *Read:* 5.1, 6.2, D29, D71, D85, D153. *Build:* a schema `formula` field is a derived value in the same tier as a derivation rule. An authored or app value for the key beats it on the note itself and through `nearest` on a linked note, the formula is not evaluated for that note, and an info diagnostic names the field (D153). A formula that returns `null` leaves the seed default, and a rule and a formula that disagree give no effective value. *Done when:* a test for each rule passes, on the current note and on a linked note.

---

## 5. Definition of done (every slice)

- The slice does only what it says, and only what the roadmap approves.
- Tests exist for the normal case, the roadmap's named cases, one failure
  and one edge case.
- The check passes (or fails only what already failed).
- You ran it and looked at it. UI: screenshots in every theme.
- No hardcoded names, no raw colors, no offset arithmetic outside the
  helper, no SQL or formula text from the UI, no secrets, no stray files.
- Committed alone, with a short imperative message.
- Notes and report updated.