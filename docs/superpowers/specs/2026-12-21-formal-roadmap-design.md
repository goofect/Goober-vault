# Design: formal roadmap, as one rulebook plus topic specs

- **Date:** 2026-12-21
- **Status:** approved 2026-12-21, together with the product idea
- **Based on:** `goofect/Goober-vault` at `bd47bcc` (PR #240)
- **Place in repo, once approved:** `docs/superpowers/specs/2026-12-21-formal-roadmap-design.md`

## Why

Coding agents build from `docs/implementation-roadmap.md`, and `AGENTS.md` tells them to stop when it is silent. Today it is silent or out of date often enough to matter:

- 11 of the 13 new decision records (`A001`–`A009`, `A012`, `A013`) are marked "agent-chosen, flagged for review" because the roadmap left something open.
- 46 references in 39 files cite the roadmap by section number. The numbers changed in the last two revisions, so some now point to the wrong place.
- Section 0 describes merged PRs as unmerged.
- The schema exists in both Section 9 and `docs/contracts/schema.sql`, and the two differ.

**Success:** an agent can find any rule by ID, tell whether it may build it, and know which check proves it is done.

## Approaches

| Approach | Good | Bad |
| --- | --- | --- |
| One rulebook only | One place to look | Long; edge cases crowd out the rules |
| Index plus topic specs | Short, readable files | No single list of everything that must be true |
| **Both, with separate jobs (chosen)** | A complete list of rules, with room for detail | Two layers can drift apart, so a check must link them |

You asked for both. This design makes them safe together with one principle: **every fact has exactly one home.**

## Where each fact lives

| File | Holds | Never holds |
| --- | --- | --- |
| `docs/implementation-roadmap.md` (rulebook) | Purpose, invariants, requirements, build order, release gates, glossary | Status, SQL, long explanations |
| `docs/spec/<topic>.md` (topic specs) | How it behaves: formats, edge cases, examples | New rules, or rules restated in other words |
| `docs/contracts/` | Exact values: schema, defaults, expression grammar | Reasons |
| `docs/adr/` | Why a choice was made | Current behavior |
| `docs/status.md` (new) | What is built, for each ID | Requirements |
| `docs/archive/legacy-id-map.md` (new) | Where each `D#` went | Anything else |

If two files disagree, contracts win on exact values, and the rulebook wins on everything else. The disagreement itself is a bug to report.

## What a requirement looks like

This is a rulebook entry:

> #### REQ-PRP-07: A wrong type is never hidden
>
> When a property uses `union`, `intersect`, `min`, or `max`, and any contributing scope holds a value of the wrong type, the result MUST have status `invalid_type` and no value.
>
> - **Done when:** `gate_oracle_fuzz` passes with mixed valid and wrong-typed scopes in all four modes.
> - **Approval:** approved
> - **Basis:** INV-CONFLICT-01
> - **Detail:** `docs/spec/properties-and-schemas.md`, "Combining values"

The matching topic spec section explains which value counts as wrong for each mode, what `!unset` does, and how ties break. It links to `REQ-PRP-07` and does not repeat it.

The matching status row:

| ID | State | Evidence |
| --- | --- | --- |
| REQ-PRP-07 | not built | `schema.sql` and its fuzz model still use the old rule |

### Rules for writing requirements

1. **One rule per ID.** IDs are `REQ-<topic>-<number>`. They are never renumbered or reused.
2. **Existing `INV-*` IDs stay.** Code and `AGENTS.md` already cite them.
3. **MUST** is required, **SHOULD** allows a recorded exception, and **MAY** is optional.
4. **"Done when" names a check:** an existing test, a test to write, a release gate, or a manual step.
5. **Approval** is `approved`, `provisional`, `gated by <gate>`, or `deferred`. Agents build only `approved` and `provisional` items.
6. **Cite IDs, never section numbers.**

### Status values

| State | Meaning |
| --- | --- |
| `verified` | Built, and the named check passes |
| `built` | Built, but the named check is missing or manual and not yet run |
| `not built` | Approved work that remains |
| `waiting` | Gated or deferred |

## Topics

All 75 `docs/spec/D###.md` files are accounted for: 71 merge into topic specs, and 4 are not behavior.

| Code | Topic spec | Legacy files merged |
| --- | --- | --- |
| STO | `storage-and-sync.md` | D38, D45, D47, D50, D61, D65, D66, D68, D69 |
| IDN | `identity-and-catalog.md` | D18, D19, D67, D77 |
| RET | `device-retirement.md` (exists) | — |
| PAT | `patching-and-moves.md` | D37, D80 |
| PRP | `properties-and-schemas.md` | D10, D11, D12, D15, D28, D53, D54, D59, D85, D103, D121, D122, D153 |
| ONT | `ontology-and-relations.md` | D20, D26, D27, D36, D39, D55, D57, D60, D71, D79, D125, D136, D144, D145, D150 |
| VUE | `queries-and-views.md` | D21, D29, D30, D56, D63, D64, D74, D84, D90, D91, D96, D97, D99, D100 |
| EDT | `editor-and-inspector.md` | D43, D44, D78, D82, D83, D143 |
| WRK | `workbench-and-styling.md` | D31, D88, D89, D120, D124, D135 |
| EXT | `extensions-and-cli.md` | D35 |
| COL | `canvas-and-collaboration.md` | D118 |
| LIB | `docs/encyclopedia-library.md` (exists) | — |

The other four go elsewhere:

- **D22, D75, and D116** describe the old build order, which the product idea's six steps replace.
- **D101** describes the companion guides, so it goes in the documentation section. It names `docs/build-playbook.md`, which does not exist, so that reference is removed.

The merged `D###` files are then deleted. Their original decisions stay in the archived legacy roadmap, and nothing outside `docs/spec/README.md` links to them. Code comments that cite `D#` still work through the legacy map.

## Keeping the two layers together

A small check runs with the existing CI checks. It fails when:

- An ID is duplicated, or a requirement lacks "Done when" or "Approval".
- A requirement has no status row, or a status row has no requirement.
- A detail link is broken, or a topic spec cites an unknown ID.
- A file outside the archive cites a roadmap section number.

## Goals

- Every rule in the current roadmap and in the 71 merged files has a home, with its meaning unchanged.
- The previous roadmap's 12-term glossary returns, updated to match.
- `AGENTS.md` describes the new structure and how to cite it.

## Non-goals

- No new features come from this design. Feature changes come from the approved product idea, which shares its plan.
- No rewriting of ADRs, spikes, companion guides, or fixture catalogs beyond their references.
- No renaming of `D#` or `INV-*` IDs in code.

## This has failed if

- The same rule can be read in two places with different wording.
- An agent has to read a topic spec to learn that a rule exists.
- Status text returns to the rulebook.

## Order of work

Each step is one reviewable PR. `main` stays consistent after every step.

1. **Type-conflict fix.** Change the two views in `schema.sql`, the matching model in `gate_oracle_fuzz.rs`, and add direct tests.
2. **Rulebook frame.** Add the format rules, build order, glossary, legacy map, `status.md`, the check, and new `AGENTS.md` wording. The section-number rule starts as a warning.
3. **Topics, in three PRs.** Each PR moves its rules, writes its topic specs, fills in status, and deletes the merged `D###` files:
   - STO, IDN, RET, PAT
   - PRP, ONT, VUE
   - EDT, WRK, EXT, COL, LIB
4. **Clean-up.** Remove the Section 9 SQL copy and the old Section 0, replace the 46 section-number references with IDs, and turn that warning into a failure.

## Calls I made for you

Please check these while you read:

1. **The 11 agent-chosen decisions become `provisional` rules.** They are already built, so marking them provisional records reality without claiming you approved them. You can approve or change each one later.
2. **The rulebook keeps its current file path,** because `AGENTS.md`, tests, and other documents point to it.
3. **`schema.sql` stays the only schema, including its differences from the live index.** For example, A010 says live links resolve when read, while the contract stores the target. The topic spec will list these deliberate differences.
4. **Status starts from evidence.** A rule is marked `verified` only if its named check exists and passes. Anything uncertain is marked `built` or `not built`, never `verified`.
5. **The rekey rollout becomes requirements plus status.** Its PR-by-PR steps are not kept, because Git history already records them.

## Left to the builder

- The final wording and number of requirements in each topic.
- The language of the check, although it should fit the existing `tools/work.mjs`.
- How each topic spec is divided into sections.
