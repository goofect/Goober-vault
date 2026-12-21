# Build playbook

A short guide to the order work is built in. It adds no requirement: `docs/implementation-roadmap.md` (revision 3) is the spec, and where this page and the roadmap differ, the roadmap wins. Section numbers below are the roadmap's.

## How a slice is built

1. Pick one stage (section 7) or one workstream (section 8). Finish and verify it before starting the next.
2. Read the invariants (section 3, `INV-*`) that the slice touches, and its rows in the verification matrix (section 10).
3. Write the contract first when one exists: `docs/contracts/` (`schema.sql`, `defaults.toml`, `expression.ebnf`) and the JSON schemas in `spec/schemas/`. A default in code must match `defaults.toml`; `crates/core/src/defaults_contract.rs` fails when it does not.
4. Where the roadmap is silent, take the smallest choice that fits (declare, don't hardcode; notes first), record it as an ADR in `docs/adr/`, and flag it for review. Do not guess quietly.
5. Add tests from the matrix with the change. Use neutral fixture names (`item`, `entry`, `topic`).
6. Report what changed, what was deferred, and any roadmap point that looks wrong. Do not edit the roadmap unless the task is to update it.

## Order of the stages

| Stage | Delivers |
| --- | --- |
| 0 | Baseline kept, SQLite version and Cargo gate, storage safety |
| 1 | Vault identity, catalog, transfer, cloud-sync resilience, device retirement (`docs/spec/device-retirement.md`) |
| 2 | Offsets, patching, metadata, enrichment (O1) |
| 3 | Expression evaluator, queries, qualifiers, inference (O2), views |
| 4 | CodeMirror sessions, live mirrors, Live Preview, undo |

## Workstreams and what they wait for

| Workstream | Starts after |
| --- | --- |
| W1 workbench | Stage 2, W2a (editor panels need Stage 4) |
| W1b layout maker | W1 |
| W2a tokens and theme loader | Stage 0 |
| W2b window materials | W2a |
| W2c free-form CSS and style maker | W2a, W1, W5 (`data-style` needs W3) |
| W3 visual rules | Stage 3 expressions, W2a |
| W4 extension sandbox | W1 registry, Stage 2 patches, Stage 3 queries |
| W5 CLI, migrations, context slices, O3 | Stage 2 patches, Stage 3 queries |
| W6 spatial canvas | Stage 4 sessions, W1, Stage 3 predicates |
| W7 collaboration | Stage 4 sessions, undo |
| W8 Encyclopedia Library | Stage 2, Stage 3, W1, W2a |

## Checks before a slice is done

Rust formatting, `cargo clippy -- -D warnings` and tests; frontend typecheck and tests; generated Host bindings current; the index regression harness green after any indexing or schema change. If a check cannot run, say so plainly.
