# Status

What is built, for each requirement in [the rulebook](implementation-roadmap.md). One row per requirement, under its topic:

```markdown
| REQ-ONT-01 | verified | `undeclared_typed_links_are_relations_in_a_plain_vault` |
```

The states are `verified` (built, and the named check passes), `built` (built, but the check is missing, or manual and not yet run), `not built`, and `waiting` (gated or deferred). Use `verified` only after running the check.

## STO: Storage and sync

| ID | State | Evidence |
| --- | --- | --- |

## IDN: Identity and catalog

| ID | State | Evidence |
| --- | --- | --- |

## RET: Device retirement

| ID | State | Evidence |
| --- | --- | --- |

## PAT: Patching and moves

| ID | State | Evidence |
| --- | --- | --- |

## PRP: Properties and schemas

| ID | State | Evidence |
| --- | --- | --- |
| REQ-PRP-01 | verified | `AddPropertyForm.test.tsx`, `PropertyInspector.test.tsx` |
| REQ-PRP-02 | verified | the named tests in `crates/core/src/session/tests.rs`, `DefineTypeDialog.test.tsx` |

## ONT: Ontology and relations

| ID | State | Evidence |
| --- | --- | --- |
| REQ-ONT-02 | verified | the three named tests in `crates/core/src/session/tests.rs` |
| REQ-ONT-03 | verified | `DefineRelationDialog.test.tsx`, `PropertyInspector.test.tsx` |

## VUE: Queries and views

| ID | State | Evidence |
| --- | --- | --- |

## EDT: Editor and inspector

| ID | State | Evidence |
| --- | --- | --- |

## WRK: Workbench and styling

| ID | State | Evidence |
| --- | --- | --- |

## EXT: Extensions and CLI

| ID | State | Evidence |
| --- | --- | --- |

## COL: Canvas and collaboration

| ID | State | Evidence |
| --- | --- | --- |

## LIB: Encyclopedia Library

| ID | State | Evidence |
| --- | --- | --- |
