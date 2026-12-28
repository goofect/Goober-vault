# Mapping Coverage Report Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show which types, properties and relations have no standard RDF term, and what `trig-1.1` export leaves out.

**Architecture:** One pure function beside the RDF mapping builds a `Coverage` from the same inputs `trig` uses. The CLI and a read-only dialog show it.

**Tech Stack:** Rust (notes-core, notes CLI, Tauri, ts-rs), SolidJS.

**Spec:** `docs/superpowers/specs/2026-12-28-mapping-coverage-design.md`

## Global Constraints

- Writes nothing, fetches nothing, changes no exit code, adds nothing to Problems.
- No built-in type, property or relation name (INV-OPEN-01). Sample data uses neutral names (`item`, `owner`, `status`, `related`).
- No new dependencies.
- `ONT-44`, approval `provisional`.
- Palette title exactly `RDF coverage`; command id `mapping.coverage`; CLI `notes mapping-coverage <vault> --index <file>`.
- Branch `claude/mapping-coverage` from `main`, after the pending `claude/picked-paths` changes are committed there. One-line commits as `goofect <335154754+goofect@users.noreply.github.com>`; never commit `.claude/`.

## Review Focus

1. `mapping.json` with invalid JSON: every item is listed as missing and "left out" says the file is skipped. (Task 1)
2. Empty vault (no schemas, notes or relations): all groups are 0 of 0, no error. (Task 1)
3. One bad `term` on a relation stated many times: its message appears once. (Task 1)
4. A `applies_to: block` schema is not counted as a type. (Task 1)
5. A property whose only values are links is not listed. (Task 1)

---

### Task 1: Core report

**Files:**
- Create: `crates/core/src/mapping/coverage.rs`
- Modify: `crates/core/src/mapping.rs` (`mod coverage; pub use`), `crates/core/src/metadata.rs`, `crates/core/src/session/reading.rs`
- Test: `crates/core/src/mapping/tests.rs`

**Interfaces:**
- Consumes: `Mapping`, `Mapped::new(..).trig()`, `Mapped::report`, `GraphFacts`, `PredicateRegistry`, `SchemaRegistry`.
- Produces (all derive `Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS`):

```rust
pub struct CoverageItem { pub name: String, pub count: u32, pub problem: Option<String> }
pub struct CoverageGroup { pub total: u32, pub missing: Vec<CoverageItem> } // missing sorted by name
pub struct Coverage { pub types: CoverageGroup, pub properties: CoverageGroup,
                      pub relations: CoverageGroup, pub left_out: Vec<String> }
pub fn coverage(mapping: &Mapping, predicates: &PredicateRegistry, facts: &GraphFacts,
                types: &[String]) -> Coverage;
// metadata.rs
impl SchemaRegistry { pub fn note_type_ids(&self) -> Vec<String> } // applies_to Note or Both
// session/reading.rs
impl VaultSession { pub fn mapping_coverage(&self) -> Result<Coverage> }
```

Counting rules:
- types: `count` = notes matching it; covered when the first `subjects` rule for that schema has at least one `types` entry `declared_iri` accepts.
- properties: names with a non-link value in some note (same filter as `trig`: `value_type != "link"` and `without_links` is `Some`); `count` = notes.
- relations: declared names plus non-inferred stated ones; `count` = non-inferred statements; covered when `term` is usable or `scheme_terms` has the name.
- `problem`: the `declared_iri` message for an unusable term, else `None`.
- `left_out`: `trig`'s report, duplicates removed in order, then `Block properties are never exported.`

- [ ] **Step 1: Write the failing tests** in `tests.rs`, building `GraphFacts` by hand and loading predicates from a temp folder.
  - `coverage_lists_what_has_no_term_and_what_export_leaves_out`: types `["item","entry"]`, mapping types only `item`, gives `types.total == 2`, missing `["entry"]`; `owner` mapped and `status` not, gives missing `["status"]` with count 1; a link-only property is absent; declared `related` with no term stated twice has count 2; an unresolved target puts `Relations that point at no note or concept, left out: 1.` in `left_out`.
  - `coverage_reports_a_bad_term_once_and_a_skipped_mapping_file`: relation `term: "nope:x"` stated three times gives `problem.is_some()` and exactly one `left_out` line containing `nope:x`; `Mapping::from_bytes(b"{")` leaves every item missing and a line containing `is skipped`.
  - `coverage_of_an_empty_vault_is_all_zero`: all totals 0; `left_out == ["Block properties are never exported."]`.
  - In `metadata.rs` tests, `block_only_schemas_are_not_note_types`: schemas applying to note, block, both give ids of note and both.
- [ ] **Step 2:** `~/.cargo/bin/cargo test -p notes-core coverage block_only` — expect compile failure.
- [ ] **Step 3: Implement.** `coverage.rs` is a child of `mapping`, so it reads private fields. `mapping_coverage` follows `note_name` (same `published` lock and loads, `mapping_facts(false)`, correspondences loaded as `crates/cli/src/naming.rs` does).
- [ ] **Step 4:** same command — PASS.
- [ ] **Step 5:** commit `Report what RDF export has no term for and leaves out`.

### Task 2: CLI

**Files:** Modify `crates/cli/src/main.rs`, `crates/cli/src/naming.rs`, `docs/spec/extensions-and-cli.md`; Test `crates/cli/tests/graph_export.rs`.

**Interfaces:**
- Consumes: Task 1 `coverage`, `SchemaRegistry::note_type_ids`.
- Produces: `Command::MappingCoverage { vault: PathBuf, index: PathBuf }`; `naming::coverage(vault: &Vault, index: &IndexReader, json: bool) -> Result<(), String>`.

Text output (`--json` prints the `Coverage` value):

```
Types without a class: 1 of 2
  entry (1)
Properties without a term: 1 of 2
  status (1)
Relations without a term: 1 of 1
  related (2)
Left out of export
  Block properties are never exported.
```

A `problem` follows its item as `  related (2) - <message>`.

- [ ] **Step 1: Write the failing test** `mapping_coverage_prints_gaps_and_writes_nothing`: run on a fixture vault and built index; stdout contains `Types without a class:` and `Left out of export`; exit 0 with gaps present; vault files and index bytes unchanged.
- [ ] **Step 2:** `~/.cargo/bin/cargo test -p notes-cli --test graph_export mapping_coverage` — FAIL, unrecognized subcommand.
- [ ] **Step 3: Implement**, opening with `open` and `open_index`.
- [ ] **Step 4:** same command — PASS.
- [ ] **Step 5:** commit `Add the mapping-coverage command`.

### Task 3: Palette command and dialog

**Files:**
- Create: `app/src/features/definitions/CoverageDialog.tsx`, `CoverageDialog.test.tsx`
- Modify: `app/src-tauri/src/commands/definitions.rs`, `app/src-tauri/src/lib.rs` (both lists where `concept_card` appears), `app/src/host/api/definitions.ts`, `app/src/features/definitions/dialogState.ts`, `app/src/App.tsx`, `app/src/commands.ts` (entry and `NEEDS_VAULT`, not `WRITING_COMMANDS`), `app/src/features/commands/commandIcons.ts` if its test asks, generated bindings

**Interfaces:**
- Consumes: `VaultSession::mapping_coverage`.
- Produces: Tauri `mapping_coverage() -> HostResult<Coverage>`; `host.mappingCoverage(): Promise<Coverage>` (wired like `relationDefine`); `coverageRequest` / `setCoverageRequest(Coverage | null)`.

- [ ] **Step 1: Write the failing test** `shows each group's gaps and what is left out`, following `ConceptCardDialog.test.tsx`: request with one missing type, no missing property, and one `left_out` line renders `Types without a class`, `1 of 2`, the item name, `0 of 2` for properties, the line, and a `Close` button that clears the request. Add `the RDF coverage command needs a vault and stays when read-only` to `app/src/commands.test.ts`.
- [ ] **Step 2:** `cd app && npx vitest run CoverageDialog commands` — FAIL.
- [ ] **Step 3: Implement.** Add the Tauri command (like `concept_card`), run `~/.cargo/bin/cargo run -p notes-app --example export_host_bindings`, then the dialog on `ConceptCardDialog.tsx`'s pattern (`data-dialog="definition"`, `definition-list`, focus returns to opener). The command fetches, then sets the request; report a failure as `concept_card` failures are reported.
- [ ] **Step 4:** the vitest command and `~/.cargo/bin/cargo test -p notes-app --test host_bindings` — PASS.
- [ ] **Step 5:** commit `Show RDF coverage from the command palette`.

### Task 4: Requirement and docs

**Files:** Modify `docs/implementation-roadmap.md`, `docs/status.md`, `docs/spec/ontology-and-relations.md`, `docs/how-the-app-works.md`.

- [ ] **Step 1:** Add `ONT-44: What export has no term for can be listed` after `REQ-ONT-43`: a report MUST list note types, file-level properties and relations with no usable term and the export's own messages, and MUST write nothing. Done when: the Task 1 to 3 test names. Approval provisional. Add the spec section "Mapping coverage" (the counting rules above) and the status row.
- [ ] **Step 2:** `export PATH="$HOME/.cargo/bin:$PATH"; node tools/work.mjs check` — exit 0.
- [ ] **Step 3:** commit `Specify the mapping coverage report`.
