# Goober-vault: Clean Core Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make typed links and properties work without hand-written files, and turn the roadmap into a rulebook that agents can build from.

**Architecture:** Two small core fixes come first. The roadmap then becomes a rulebook (`REQ-*` rules), topic specs, and a status file, tied together by a CI check. The remaining tasks add on-screen ways to do what now needs JSON, then remove duplicate features.

**Tech Stack:** Rust (`notes-core`, Tauri 2), SolidJS, CodeMirror 6, SQLite, Vitest, Node scripts in `tools/`.

**Spec:** `docs/superpowers/specs/2026-12-21-formal-roadmap-design.md` and `docs/superpowers/specs/2026-12-21-goober-vault-product-idea.md`. Task 3 adds both to the repo.

**Written against:** `main` at `bd47bcc` (PR #240). Before starting, check open pull requests for changes to `relation_cache.rs`, `schema.sql`, or the roadmap.

## Global Constraints

- One pull request per task. `main` stays green after each.
- Write the failing test first, and see it fail.
- No code names a note type, property, relation, view, or panel (INV-OPEN-01). No starter content.
- Use neutral names in examples: `item`, `entry`, `Alpha`, `Bravo`.
- Never overwrite a file that changed since it was read. Refuse, and say so.
- The UI sends typed requests, never SQL, formulas, or byte offsets.
- Interface text says "relation," "type," and "property." It never says "predicate," "ontology," "facet," or "assertion."
- After Task 3, any task that changes behavior also updates its `REQ-*` rule, topic spec, and status row.
- After changing Host types, run `cargo run -p notes-app --example export_host_bindings`.
- Commit under the repo's neutral identity, and leave no scratch files.
- Finish every task with `node tools/work.mjs check`. Expected: a line starting `pass:`.

If checks run as root, five tests about unreadable or unwritable files fail (three in `notes-core`, two in `notes-cli`). They also fail on unchanged code. Run as a normal user.

## Review Focus

Most likely first. Each has a test in the task shown.

1. **A hand-edited settings file changes while a dialog is open.** The app refuses to save and keeps the hand edit. (Task 9)
2. **`predicates.json` contains a typing mistake.** The dialog explains, and the file stays byte-identical. (Task 9)
3. **Copied text also carries an image,** as office apps do. The text is pasted, not a picture of it. (Task 12)
4. **Two pasted images get the same name.** The second gets a new name, and the first is untouched. (Task 12)
5. **The vault is read-only.** Add, Define, and image paste are unavailable, and nothing is written. (Tasks 8, 10, 11, 12)

## Order

| Part | Tasks | Result |
| --- | --- | --- |
| **A. Fix the core** | 1–2 | Conflicts are honest, and typed links work in any vault |
| **B. Formal roadmap** | 3–7 | Rulebook, topic specs, status, and check |
| **C. Easy to reach** | 8–14 | No JSON needed for everyday use |
| **D. Combine duplicates** | 15–19 | Fewer ideas to learn |

Part C can start once Task 3 lands. Tasks 4–6 can run beside it.

---

## Part A: Fix the core

### Task 1: Never hide a wrong type behind `'valid'`

**Files:**
- Modify: `docs/contracts/schema.sql` (`effective_list_properties`, `effective_extreme_properties`)
- Modify: `crates/core/tests/gate_oracle_fuzz.rs` (`model_list_inner`, `model_extreme`)
- Test: `crates/core/tests/schema_contract.rs`

**Interfaces:** Produces the rule that Task 5 records as a `REQ-PRP-*` requirement. The live app already withholds the value in this case, so it needs no change.

- [ ] **Step 1: Write the failing test** `one_wrong_typed_scope_is_an_invalid_type_in_every_combining_mode`

Use a file scope and a block scope. For each row, run it with the wrong type on the block, then on the file.

| Mode | Good value | Wrong value | Expected |
| --- | --- | --- | --- |
| `union`, `intersect` | list `["x"]` | text `oops` | status `invalid_type`; `value_text`, `source_scope_id`, and `origin` are NULL |
| `min`, `max` | number `5` in `value_int` | text `oops` | status `invalid_type`; all value columns, `source_scope_id`, and `origin` are NULL |

- [ ] **Step 2: Run it.** `cargo test -p notes-core --test schema_contract one_wrong_typed`. Expected: FAIL, with `valid` returned.
- [ ] **Step 3: Change the views**
  - List view: add `OR d.list_badtype_cnt > 0` to the three `THEN NULL` conditions, and make the status branch `WHEN d.list_badtype_cnt > 0 THEN 'invalid_type'`.
  - Extreme view: add `AND d.extreme_badtype_cnt = 0` to the six value conditions, and make the status branch `WHEN d.extreme_badtype_cnt > 0 THEN 'invalid_type'`.
  - Keep the order of the status branches: storage, duplicate, malformed, `type_conflict`, `invalid_type`.
- [ ] **Step 4: Run the gate.** `cargo test -p notes-core --test gate_oracle_fuzz`. Expected: FAIL in `effective_properties_match_the_rust_model`, because the model still holds the old rule.
- [ ] **Step 5: Change the model.** In both functions, return `invalid_type` whenever `bad_type > 0`, after the existing conflict checks.
- [ ] **Step 6: Run both test files.** Expected: PASS.
- [ ] **Step 7: Commit.** `Report a wrong-typed scope instead of hiding it`

### Task 2: Typed links are relations in a plain vault

Undeclared links already become relations, but only once some other relation is declared. With none declared, `refresh_relation_caches` returns early and skips them all.

**Files:**
- Modify: `crates/core/src/index/relation_cache.rs` (`refresh_relation_caches`)
- Modify: `crates/core/src/index/view_rows.rs`
- Modify: `crates/core/src/index.rs` (`SCHEMA_VERSION` from 43 to 44, so existing indexes rebuild)
- Create: `docs/adr/A014-undeclared-links-are-relations.md`
- Test: `crates/core/src/index/tests.rs`

**Interfaces:** Produces `pub(super) fn bracketed_link_targets(value: &Value) -> Vec<String>`.

- [ ] **Step 1: Write the failing tests.** Neither vault has a `.notes-app` folder.

`undeclared_typed_links_are_relations_in_a_plain_vault`:

| Note | Content |
| --- | --- |
| `A.md` | `- linked:: [[B]]` |
| `C.md` | Frontmatter `many: ["[[A]]", "[[B]]"]` and `words: [one, two]`, then the prose `[[A]]` |

Assert that the stored relations are exactly `A linked B`, `C many A`, and `C many B`. Assert that `cache_inferred_edges` is empty.

`the_first_and_last_undeclared_relation_come_and_go_incrementally`: sync a vault with no typed links, add one, sync, remove it, and sync. Assert 0, 1, then 0 stored relations, and an empty `cache_relation_edges` at the end.

- [ ] **Step 2: Run them.** `cargo test -p notes-core --lib -- undeclared_typed the_first_and_last`. Expected: both FAIL.
- [ ] **Step 3: Narrow the early return.** Skip the work only when none of these exist:
  - A `field_rules` row with a mirror or `relation=1` (as now)
  - A property with `value_type='link'`
  - A property with `value_type='list'` whose `value_json` contains `[[`
  - A `relation_edges` row
  - A `cache_relation_edges` row, or the last removed relation leaves a stale copy
- [ ] **Step 4: Ignore plain words in lists.** Implement `bracketed_link_targets`, which returns only `[[...]]` items. Use it for list values whose key is neither a declared relation nor a `relation=1` field. Without this, `tags: [one, two]` creates broken relations.
- [ ] **Step 5: Run the core tests.** `cargo test -p notes-core`. Expected: PASS.
- [ ] **Step 6: Try it by hand.** Index a plain vault, then run `notes graph-export --format csv-edges`. Expected: one line per typed link.
- [ ] **Step 7: Write A014.** An undeclared typed link is a plain relation with no inverse, chain, or checks. Legacy Section 6.1 stated this rule.
- [ ] **Step 8: Commit.** `Make typed links relations without a declaration`

---

## Part B: Formal roadmap

### Task 3: Rulebook frame, status file, and check

**Files:**
- Create: `tools/check-spec.mjs`, `tools/check-spec.test.mjs`
- Create: `docs/status.md`, `docs/archive/legacy-id-map.md`
- Create: the two spec files and this plan under `docs/superpowers/`
- Modify: `docs/implementation-roadmap.md`, `AGENTS.md`, `.github/workflows/checks.yml` ("Tool tests" step)

**Interfaces:** Produces `checkSpec({ rulebook, status, legacyMap, files, strictSections }) => { errors: string[], warnings: string[] }`, where `files` maps repo paths to text.

Requirement format:

```markdown
#### REQ-ONT-01: Typed links work without setup

A property whose value is a `[[link]]` MUST be stored as a relation under its own name, declared or not.

- **Done when:** `undeclared_typed_links_are_relations_in_a_plain_vault` passes.
- **Approval:** approved
- **Detail:** [Undeclared relations](spec/ontology-and-relations.md#undeclared-relations)
```

`Detail` is optional. Status rows are `| REQ-ONT-01 | verified | <evidence> |`. Legacy map rows are `| D10 | REQ-PRP-01 |`, and the target may also be an ADR or a file path.

- [ ] **Step 1: Write the failing tests.** One case for each error, plus one valid case with no errors:
  - A duplicate ID
  - A missing "Done when" or "Approval"
  - An approval other than `approved`, `provisional`, `gated by <gate>`, or `deferred`
  - A requirement with no status row, and a status row with no requirement
  - A state other than `verified`, `built`, `not built`, or `waiting`
  - A broken "Detail" link
  - An unknown `REQ-*` ID in any topic spec
  - A missing `D1`–`D157` entry, or a map target that does not exist
  - A roadmap section number cited outside `docs/archive/`: a warning, or an error when `strictSections` is true
- [ ] **Step 2: Run them.** `node tools/check-spec.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement `checkSpec`,** with a command-line entry that reads the repo, prints problems, and exits 1 on any error.
- [ ] **Step 4: Restructure the rulebook,** in this order:
  1. The product idea: the one-line idea, three promises, five user ideas, and what the app is not
  2. How to read a requirement
  3. Invariants, with their `INV-*` IDs unchanged
  4. Build order: the product idea's six steps
  5. Release gates
  6. Topics, with old text kept under each topic until Tasks 4–6
  7. Deferred work: the product idea's "Pause" list
  8. Glossary: the 12 terms from revision `3-standalone`, found with `git show 50964a2^:docs/implementation-roadmap.md`
- [ ] **Step 5: Move the legacy map** to `docs/archive/legacy-id-map.md`, one row per `D#`. Until Tasks 4–6, a merged file's target is its current `docs/spec/D###.md` path.
- [ ] **Step 6: Update `AGENTS.md`.** Name the rulebook, topic specs, contracts, ADRs, and status file, and say what each holds. Agents build only `approved` and `provisional` rules, and cite IDs rather than section numbers.
- [ ] **Step 7: Add both commands to CI** and run them. Expected: no errors; section-number warnings are allowed for now.
- [ ] **Step 8: Commit.** `Turn the roadmap into a rulebook with a status file and a check`

### Tasks 4–6: Move the topics

Each task is one pull request that uses the same steps.

| Task | Topics | Also covers |
| --- | --- | --- |
| **4** | `STO`, `IDN`, `RET`, `PAT` | Stage 0 and 1 text; A009 |
| **5** | `PRP`, `ONT`, `VUE` | Stage 2 and 3 text; A001–A008, A010; Tasks 1 and 2 |
| **6** | `EDT`, `WRK`, `EXT`, `COL`, `LIB` | Stage 4 and `W1`–`W8` text; A012, A013 |

**Files:** the topic specs and merged `D###.md` files listed under "Topics" in the formal-roadmap design. Also modify `docs/spec/README.md`, `docs/status.md`, and `docs/archive/legacy-id-map.md`.

- [ ] **Step 1: Point the map at requirements first.** Change each merged `D#` row to its new `REQ-*` ID. Run `node tools/check-spec.mjs`. Expected: errors listing every requirement still to write.
- [ ] **Step 2: Write the requirements.** One rule each, using MUST, SHOULD, or MAY. "Done when" names an existing test, a test to write, a gate, or a manual step.
- [ ] **Step 3: Write the topic specs.** Explain formats, edge cases, and examples, and link to the requirement instead of repeating it. In `PRP`, describe schema formulas and `[[derive]]` rules together as "Computed properties." In `WRK`, describe theme tokens, visual rules, and CSS together as "Look."
- [ ] **Step 4: Mark agent-chosen ADRs `provisional`.** These are A001–A009, A012, and A013.
- [ ] **Step 5: List deliberate differences** between `schema.sql` and the live index in the topic spec, such as A010.
- [ ] **Step 6: Fill in status from evidence.** Run each named check. Use `verified` only if it passes, `built` if the check is missing or manual, and `not built` otherwise.
- [ ] **Step 7: Delete the merged `D###.md` files** and the text they replaced in the rulebook.
- [ ] **Step 8: Run the check.** Expected: no errors.
- [ ] **Step 9: Commit.** `Move <topics> into the rulebook and topic specs`

### Task 7: Finish the move

**Files:** `docs/implementation-roadmap.md`, `.github/workflows/checks.yml`, and the files listed by the section-number warnings (about 39).

- [ ] **Step 1: Remove the Section 9 SQL** and link to `docs/contracts/schema.sql`. Update that file's header comment, which still calls the roadmap the source.
- [ ] **Step 2: Remove what is left of Section 0.** The rekey history stays in Git.
- [ ] **Step 3: Remove the reference to `docs/build-playbook.md`,** which does not exist.
- [ ] **Step 4: Replace each section-number reference** with a `REQ-*` or `INV-*` ID, or a file link.
- [ ] **Step 5: Turn on strict sections in CI.** Run `node tools/check-spec.mjs --strict-sections`. Expected: no errors or warnings.
- [ ] **Step 6: Commit.** `Cite rules by ID and drop the schema copy`

---

## Part C: Easy to reach

### Task 8: Add any property

**Files:**
- Create: `app/src/features/editor/AddPropertyForm.tsx`, `AddPropertyForm.test.tsx`
- Modify: `app/src/features/editor/PropertyInspector.tsx` (beside the current "Add property" menu)

**Interfaces:**
- Produces: `type NewPropertyType = "text" | "number" | "boolean" | "date" | "link" | "list"`
- Produces: `propertyValue(type, text): { ok: true; value: unknown } | { ok: false; message: string }`
- Produces: `AddPropertyForm(props: { existing: readonly string[]; disabled: boolean; onAdd(key: string, value: unknown): Promise<boolean> })`
- Consumes: `applyMarkdownPatch(target, key, { kind: "add", value }, revision)`. The core already accepts undeclared keys.

- [ ] **Step 1: Write the failing tests**
  - Values: number `"3"` → `3`; number `"x"` → error; boolean `"yes"` → `true`; link `"Bravo"` and `"[[Bravo]]"` → `"[[Bravo]]"`; list `"a, b"` → `["a", "b"]`.
  - Names: empty, already used in any letter case, or containing `:`, `[`, `]`, or a line break → error, and `onAdd` is not called.
  - The form shows for a note with no type.
  - The form is disabled in a read-only vault.
  - A failed `onAdd` keeps what the user typed.
- [ ] **Step 2: Run them.** `cd app && npx vitest run src/features/editor/AddPropertyForm.test.tsx`. Expected: FAIL.
- [ ] **Step 3: Implement the form.** The person picks the type, which defaults to Text, so the UI never guesses it. Keep the menu for fields that a type declares.
- [ ] **Step 4: Run the inspector tests.** `npx vitest run src/features/editor`. Expected: PASS.
- [ ] **Step 5: Commit.** `Add any property from the inspector`

### Task 9: Save a relation definition (core and Host)

**Files:**
- Create: `crates/core/src/session/definitions.rs`, `app/src-tauri/src/commands/definitions.rs`, `app/src/host/api/definitions.ts`
- Modify: `app/src-tauri/src/lib.rs`, `app/src/host/index.ts`
- Test: `crates/core/src/session/tests.rs`

**Interfaces:** Produces:

```rust
pub struct RelationDraft { pub inverse: Option<String>, pub symmetric: bool, pub transitive: bool, pub single: bool }
pub struct RelationDefinition { pub name: String, pub declared: bool, pub draft: RelationDraft, pub file_hash: Option<String> }
impl VaultSession {
    pub fn relation_definition(&self, name: &str) -> Result<RelationDefinition>;
    pub fn define_relation(&self, name: &str, draft: &RelationDraft, expected_hash: Option<&str>) -> Result<RelationDefinition>;
}
```

Host commands are `relation_definition` and `relation_define`. Client methods are `relationDefinition(name)` and `relationDefine(name, draft, expectedHash)`.

- [ ] **Step 1: Write the failing tests**
  - `defining_a_relation_creates_the_file_and_its_inverse_works`: define `linked` with inverse `linked_from`, sync, and assert the inferred reverse edge.
  - `defining_a_relation_keeps_other_entries_and_unknown_keys`: `range`, `promote`, and other relations survive.
  - `a_hand_edit_made_meanwhile_is_kept`: a different `expected_hash` returns `Error::StalePlan`, and the file's bytes are unchanged.
  - `an_unreadable_definition_file_is_left_alone`: invalid JSON returns `Error::UnsafePatch`, and the file's bytes are unchanged.
  - `contradictory_relation_answers_are_refused`: `symmetric` with an `inverse`, or an inverse equal to the name, returns `Error::InvalidQuery`.
  - `a_read_only_vault_refuses_definitions`
- [ ] **Step 2: Run them.** `cargo test -p notes-core --lib -- relation definition`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `save_saved_view`: call `writable()`, take `save_lock`, check the hash, and write with `write_atomic`. `single` maps to `"cardinality": "one"`. Validate with `PredicateRegistry::from_bytes`, and refuse if it reports a new diagnostic. The saved file is pretty-printed with keys in alphabetical order.
- [ ] **Step 4: Add the commands and client, and regenerate bindings.** Run `cargo test -p notes-app --test host_bindings`. Expected: PASS.
- [ ] **Step 5: Commit.** `Save relation definitions from the app`

### Task 10: Define a relation on screen

**Files:**
- Create: `app/src/features/definitions/DefineRelationDialog.tsx`, its test, and `dialogState.ts`
- Modify: `app/src/App.tsx`, `app/src/commands.ts`, `app/src/features/editor/PropertyInspector.tsx`

**Interfaces:** Consumes Task 9's client methods. Produces `openDefineRelation(name?: string): void` and the command `relation.define`, titled "Define a relation."

| Question | Field |
| --- | --- |
| "What is it called from the other note?" (optional) | `inverse` |
| "Does it mean the same in both directions?" | `symmetric` |
| "Does it carry on through a chain?" with the help text "If Alpha links to Bravo and Bravo links to Charlie, Alpha also links to Charlie." | `transitive` |
| "Can a note have only one?" | `single` |

- [ ] **Step 1: Write the failing tests**
  - "Define" appears on an inspector row whose value is a link, and opens the dialog with that name.
  - Answers already in the file are filled in.
  - Choosing "both directions" clears and disables the first question.
  - A refused save shows "This file changed since you opened it. Review it and try again," and keeps the answers.
  - The button and command are unavailable in a read-only vault.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement,** using `ConstructorPicker` as the pattern for the dialog, focus return, and keyboard use.
- [ ] **Step 4: Run** `npx vitest run src/features/definitions src/commands.test.ts`. Expected: PASS.
- [ ] **Step 5: Commit.** `Define a relation without editing JSON`

### Task 11: Make a type from a note

**Files:**
- Modify: the three `definitions` files from Task 9, `app/src-tauri/src/lib.rs`, `app/src/commands.ts`, `app/src/App.tsx`
- Create: `app/src/features/definitions/DefineTypeDialog.tsx` and its test

**Interfaces:** Produces:

```rust
pub enum TypeMatch { Property { key: String, value: String }, Folder(String) }
pub struct TypeField { pub key: String, pub value_type: PropertyType, pub required: bool }
pub struct TypeDraft { pub id: String, pub matches: TypeMatch, pub fields: Vec<TypeField> }
impl VaultSession { pub fn define_type(&self, draft: &TypeDraft) -> Result<String>; } // the new file's path
```

The Host command is `type_define`. The palette command is `type.define`, titled "Make a type from this note."

- [ ] **Step 1: Write the failing core tests**
  - `a_defined_type_matches_the_note_it_came_from`: define, sync, and assert that the note's schema IDs contain the new ID.
  - `defining_a_type_never_replaces_a_file`: an existing ID returns `Error::StalePlan`.
  - `type_ids_are_safe_file_names`: accept `^[a-z0-9][a-z0-9-]{0,63}$` and refuse anything else.
  - `a_read_only_vault_refuses_types`
- [ ] **Step 2: Write the failing UI tests.** The dialog lists the note's own properties and their types, all optional by default. It offers "Notes where [property] is [value]" and "Notes in [folder]." It is unavailable in a read-only vault.
- [ ] **Step 3: Run both.** Expected: FAIL.
- [ ] **Step 4: Implement.** Write `.notes-app/schemas/<id>.schema.json` with these fields:

| Type | JSON |
| --- | --- |
| text, enum | `{"type":"string"}` |
| number, boolean | `{"type":"number"}`, `{"type":"boolean"}` |
| date, datetime | `{"type":"string","format":"date"}`, `{"type":"string","format":"date-time"}` |
| link | `{"type":"string","x-notes":{"kind":"link"}}` |
| list | `{"type":"array"}` |

This task only creates types. Editing one still means editing its file.

- [ ] **Step 5: Run the tests and regenerate bindings.** Expected: PASS.
- [ ] **Step 6: Commit.** `Make a type from a note`

### Task 12: Paste and drop images

**Files:**
- Create: `app/src/features/editor/imageInsert.ts` and its test
- Modify: `app/src/features/editor/extensions.ts`, `app/src/features/note-view/NoteView.tsx`, `crates/core/src/session/files.rs`, `app/src-tauri/src/commands/files.rs`, `app/src-tauri/src/lib.rs`, `app/src-tauri/tauri.conf.json`

**Interfaces:**
- Produces: `VaultSession::save_attachment(&self, note_path: &str, name: &str, bytes: &[u8]) -> Result<String>`, built on `ops::create_free_file`
- Produces: Host command `attachment_save`. Send the bytes as a raw request body, with the note path and file name in URL-encoded headers.
- Produces: `imagesToInsert(transfer: DataTransfer, source: "paste" | "drop"): File[]` and `pastedImageName(mime: string, now: Date): string`

- [ ] **Step 1: Write the failing tests**
  - Core: the file is saved in the note's folder; a repeated name gets a new name and leaves the first file unchanged; a name containing a path separator is refused; more than 25 MiB is refused; a read-only vault refuses.
  - UI: a pasted PNG at 2026-12-21 09:30:05 is named `Pasted image 20261221093005.png`; a dropped file keeps its name; a paste that also contains `text/plain` returns no images; the note gets `![[<saved name>]]` at the cursor or drop point; a failed save inserts nothing and shows the error.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement** for PNG, JPEG, GIF, and WebP. Set `"dragDropEnabled": false` on the main window, so the web view receives dropped files.
- [ ] **Step 4: Check by hand** on each available system that dropping an image, dragging a block, and dragging a layout panel all work. Record the systems tested in the status row (INV-PLAT-01).
- [ ] **Step 5: Commit.** `Paste and drop images into notes`

### Task 13: Note outline

**Files:**
- Create: `app/src/features/sidebar/Outline.tsx` and its test
- Modify: `app/src/features/sidebar/Sidebar.tsx`, `app/src/state/vault.ts` (`sidebarView` gains `"outline"`), `app/src/commands.ts` (`show-outline`, titled "Show outline")

**Interfaces:** Consumes `host.noteBlocks(path)` and `openNote(path, line)`.

The outline is a third sidebar tab beside Notes and Tags, so it needs no layout change.

- [ ] **Step 1: Write the failing tests**
  - Headings are listed in order. Depth is the number of parts in `heading_path`.
  - Choosing one opens the note at that line.
  - The list reloads when the note or `state.indexVersion` changes.
  - A note without headings shows "No headings in this note."
  - Left, Right, Home, and End move between all three tabs.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement,** and replace the tab code that assumes two tabs.
- [ ] **Step 4: Run** `npx vitest run src/features/sidebar`. Expected: PASS.
- [ ] **Step 5: Commit.** `Add a note outline to the sidebar`

### Task 14: Go to note

**Files:** Modify `app/src/features/commands/CommandPalette.tsx`, `paletteState.ts`, `CommandPalette.test.tsx`, and `app/src/commands.ts`.

**Interfaces:** Changes `openCommandPalette()` in `paletteState.ts` to `openCommandPalette(mode?: "commands" | "notes")`, and passes the mode through `registerPaletteOpener`. Produces the command `note.open`, titled "Go to note," on `Mod+K`. Consumes `host.linkSuggest(query, limit)`.

A separate mode keeps note names from pushing commands out of the way.

- [ ] **Step 1: Write the failing tests**
  - `note.open` opens the palette in notes mode, labeled "Go to note."
  - Typing calls `linkSuggest(query, 20)`. An older answer never replaces a newer one.
  - Enter opens the selected note. Suggestions with a `concept` are left out.
  - `Mod+P` still lists only commands.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `npx vitest run src/features/commands src/commands.test.ts`. Expected: PASS.
- [ ] **Step 5: Commit.** `Jump to a note from the keyboard`

---

## Part D: Combine duplicates

The app has not shipped, so remove old forms outright. Add no migration code.

### Task 15: One way to build a relation from a chain

**Files:** Modify `crates/core/src/predicates.rs`, `inference_rules.rs`, `diagnostic.rs`, `index/inferred.rs`, `index/sqlite_setup.rs`, `index.rs`, `docs/contracts/schema.sql`, `spec/schemas/predicates.schema.json`, and `spec/fixtures/predicates/predicates.json`. Create `docs/adr/A015-derive-edge-replaces-property-chain.md`.

- [ ] **Step 1: Write the failing tests**
  - `property_chain_points_to_derive_edge`: a file using `property_chain` gives a diagnostic that contains `[[derive_edge]]`, and its other settings still load.
  - Move the existing chain tests to an equivalent `[[derive_edge]]` rule, and assert the same edges with rule kind `derived_rule`.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Remove `property_chain`** and the `chain` rule kind, including from the schema `CHECK`. Raise `SCHEMA_VERSION` by one. Keep `sub_property_of`.
- [ ] **Step 4: Run** `cargo test -p notes-core`. Expected: PASS.
- [ ] **Step 5: Commit.** `Use derive_edge for every relation chain`

### Task 16: Remove `in_degree`

**Files:** Modify `crates/core/src/formula.rs`, `index.rs`, `index/read_formulas.rs`, their tests, both fixtures in `spec/fixtures/rules/`, and ADR A011, which this supersedes.

- [ ] **Step 1: Write the failing test** `in_degree_is_not_a_formula_name`: a formula using `in_degree` reports an unknown name, while `in_degree_distinct` and `in_edge_count` work.
- [ ] **Step 2: Run it.** Expected: FAIL.
- [ ] **Step 3: Remove the metric.** Change fixtures and tests to `in_degree_distinct`. Its value leaves out self-links, so update expected numbers where a note links to itself.
- [ ] **Step 4: Run** `cargo test -p notes-core`, then `grep -rnw in_degree crates app/src spec`. Expected: PASS, and matches only in the new test.
- [ ] **Step 5: Commit.** `Remove the deprecated in_degree metric`

### Task 17: One Problems panel

**Files:** Modify `ProblemsPanel.tsx`, `ConflictsPanel.tsx` (renamed `ConflictList.tsx` without its own header), `ThemeDiagnostics.tsx`, `App.tsx`, and `Workspace.tsx`. Remove the `conflicts` panel kind from `layouts.rs`, `style_maker.rs`, `spec_schemas.rs`, `layouts.schema.json`, `layoutMakerModel.ts`, `layoutProjection.ts`, and `LayoutEditor.tsx`.

**Interfaces:** Produces `type ProblemFilter = "all" | "conflicts" | "reviews" | "theme"`.

- [ ] **Step 1: Write the failing tests**
  - "All" shows problems, conflicts, identity reviews, and theme warnings, and each filter shows only its own.
  - Every conflict action still works: keep value, keep schema, open copy, and compare.
  - One failed request shows its error and does not hide the other lists.
  - The app no longer shows theme warnings outside the panel.
  - A layout naming `conflicts` shows the existing "Unavailable panel" message, and the rest of the layout loads.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.** Keep the `diagnostics` panel kind, the status bar counts, and inline marks in the editor.
- [ ] **Step 4: Run** `npx vitest run src/features` and `cargo test -p notes-core`. Expected: PASS.
- [ ] **Step 5: Commit.** `Show every problem in one panel`

### Task 18: One name for the canvas

**Files:** Modify the same layout files as Task 17, plus `SavedViewPanel.tsx`, `BoardPanel.tsx` if it names the kind, and their tests.

`graph` and `canvas` panels both render `CanvasPanel`. Keep the `canvas` panel kind and remove `graph`. The saved-view file keeps `"kind": "graph"`, because `views.schema.json` and the export code use it. Interface text says "Canvas."

- [ ] **Step 1: Write the failing tests.** `graph` is not offered as a panel kind. A `canvas` panel opens a saved graph view. A layout naming `graph` shows "Unavailable panel," and the rest loads.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `npx vitest run src/features` and `cargo test -p notes-core`. Expected: PASS.
- [ ] **Step 5: Commit.** `Call the canvas a canvas everywhere`

### Task 19: Plain words, and one way into layouts

**Files:** Create `app/src/wording.test.ts`. Modify `LayoutMaker.tsx`, `LayoutEditor.tsx`, `commands.ts`, `commands.test.ts`, and the 24 core messages that start with `Predicate '`.

- [ ] **Step 1: Write the failing tests**
  - `wording.test.ts` reads every non-test `.tsx` file under `app/src/features`. It fails if text between tags, or an `aria-label`, `title`, or `placeholder` string, contains "predicate," "ontology," "facet," or "assertion" in any letter case.
  - The command `layout.edit` no longer exists, and "Edit as JSON" in the layout maker still opens the editor.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.** Change the visible words to "relation," and change the core messages from `Predicate '` to `Relation '`. Diagnostic codes and file keys stay the same.
- [ ] **Step 4: Run** `npx vitest run src/wording.test.ts src/commands.test.ts`, then `grep -rn "Predicate '" crates/core/src`. Expected: PASS, and no matches.
- [ ] **Step 5: Commit.** `Say relation, not predicate`

---

## Not in this plan

These stay as built and are marked `deferred` in the rulebook: WebGPU drawing, RDF and JSON-LD export, the SKOS check, vocabulary packs, window materials, more lens filters, and further collaboration work. Editing an existing type on screen is also left for later.
