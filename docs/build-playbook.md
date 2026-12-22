# Build playbook

A short guide to how a change is built. It adds no requirement: `docs/implementation-roadmap.md` (revision 4-rulebook) is the spec, and where this page and the roadmap differ, the roadmap wins.

## How a change is built

1. Pick one rule or one topic. The [build order](implementation-roadmap.md#build-order) says what comes first. Finish and verify it before starting the next.
2. Read the [invariants](implementation-roadmap.md#invariants) (`INV-*`) the change touches, the `REQ-*` rules of its topic, and the topic spec. Build only `approved` and `provisional` rules.
3. Write the contract first when one exists: `docs/contracts/` (`schema.sql`, `defaults.toml`, `expression.ebnf`) and the JSON schemas in `spec/schemas/`. A default in code must match `defaults.toml`; `crates/core/src/defaults_contract.rs` fails when it does not.
4. Where the roadmap is silent, take the smallest choice that fits (declare, don't hardcode; notes first), record it as an ADR in `docs/adr/`, and flag it for review. Do not guess quietly.
5. Add the tests the rule's "Done when" line names. Use neutral fixture names (`item`, `entry`, `topic`).
6. Update the rule, its topic spec and its row in [status.md](status.md) in the same pull request.
7. Report what changed, what was deferred, and any roadmap point that looks wrong. Do not edit the roadmap unless the task is to update it.

## Checks before a change is done

`node tools/work.mjs check` runs the checks: the spec check, Rust formatting, `cargo clippy -- -D warnings` and tests, the frontend typecheck and tests, and the generated Host bindings. The index regression harness must stay green after any indexing or schema change. If a check cannot run, say so plainly. The gates that block a release are in [release-gates.md](release-gates.md).
