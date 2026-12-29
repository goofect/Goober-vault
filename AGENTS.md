# AGENTS.md

Instructions for coding agents (Codex, Claude, or any other) working in this repository.

## What this project is

A desktop notes app for Obsidian-compatible Markdown vaults.

- Core in Rust. Desktop shell in Tauri. UI in SolidJS with CodeMirror 6.
- Markdown files are the portable source of truth. App-owned durable state lives in `.notes-app/` inside the vault. A SQLite index is derived, per user, stored outside the vault, and always rebuildable.
- The goal is an app with no built-in note types, property names, predicates, views, or layouts. Users declare all of them in files.

## Start here

1. [`docs/architecture.md`](docs/architecture.md): how the code is laid out, how data flows, and the steps for adding a feature.
2. The tables below: "Source of truth" and "Where each topic is specified".
3. The `INV-*` invariants and the `REQ-*` rules of your topic in the rulebook. Do not read the whole rulebook.

## Source of truth

`docs/implementation-roadmap.md` (the rulebook, revision 4-rulebook) is the spec. Every fact has one home:

| File | Holds |
| --- | --- |
| `docs/architecture.md` | How the code works today and where a change goes |
| `docs/implementation-roadmap.md` | Purpose, invariants (`INV-*`), requirements (`REQ-*`), build order, release gates, glossary |
| `docs/spec/<topic>.md` | How it behaves: formats, edge cases, examples. No new rules |
| `docs/contracts/` | Exact values: schema, defaults, expression grammar |
| `docs/status.md` | What is built, for each requirement |

If two files disagree, contracts win on exact values and the rulebook wins on everything else. Report the disagreement. `D#` numbers in comments name past decisions whose log is only in Git history.

### Where each topic is specified

| Topic | Read |
| --- | --- |
| Vault layout, index, sync folders | [spec/storage-and-sync.md](docs/spec/storage-and-sync.md) |
| Block IDs and the catalog | [spec/identity-and-catalog.md](docs/spec/identity-and-catalog.md), [spec/device-retirement.md](docs/spec/device-retirement.md) |
| Writing to a note safely, block moves | [spec/patching-and-moves.md](docs/spec/patching-and-moves.md) |
| Properties, scopes, schemas | [spec/properties-and-schemas.md](docs/spec/properties-and-schemas.md) |
| Relations, concepts, mappings | [spec/ontology-and-relations.md](docs/spec/ontology-and-relations.md) |
| Formulas and views | [spec/queries-and-views.md](docs/spec/queries-and-views.md) |
| Editor, inspector, Markdown syntax | [spec/editor-and-inspector.md](docs/spec/editor-and-inspector.md), [obsidian-syntax.md](docs/obsidian-syntax.md) |
| Layouts, themes, styling | [spec/workbench-and-styling.md](docs/spec/workbench-and-styling.md), [free-form-css.md](docs/free-form-css.md) |
| Encyclopedia Library and PDF conversion | [encyclopedia-library.md](docs/encyclopedia-library.md) |
| Extensions and the CLI | [spec/extensions-and-cli.md](docs/spec/extensions-and-cli.md) |
| Real-time collaboration and canvas | [spec/canvas-and-collaboration.md](docs/spec/canvas-and-collaboration.md) |

Running and shipping: [development.md](docs/development.md) (setup and commands), [release-gates.md](docs/release-gates.md), [install.md](docs/install.md) (for people installing the app).

Before changing code, read the invariants and the rules of the topic you are working in.

- Build only `approved` and `provisional` rules. A `deferred` or `gated by <gate>` rule is not approved to build. Build only the spike harness or reader support the rulebook names, and report results. Do not invent results.
- Cite `REQ-*` and `INV-*` IDs, never section numbers.
- When your task changes behavior, update the requirement, its topic spec (if it exists), and its row in `docs/status.md` in the same pull request. Use `verified` only after running the check the rule names. `node tools/check-spec.mjs` checks that these stay consistent.
- Do not otherwise edit the rulebook unless the task is to update it. If you think it is wrong, unclear, or contradicts the code, say so in your report and ask.
- Build the committed rulebook. A draft with uncommitted changes is not approval: report what differs and wait for it to be committed.
- When the rulebook is silent or ambiguous, do not guess. Record the question and continue with the parts that are clear.

## Architecture rules you must not break

1. **Declare, don't hardcode (INV-OPEN-01).** No code names a note type, property, predicate, view, panel, or layout. These come from files in `.notes-app/`. Code supplies primitives only: value types, the expression grammar, view kinds, the patch path, a minimal fallback layout and keymap, the task-status fallback, and the interop keys `tags` and `aliases`. Deleting every declared file must still leave a working app.
2. **No modes.** There are no built-in workspace modes (legacy D8).
3. **App state lives in `.notes-app/`.** There is no `.vault/` directory (INV-DIR-01).
4. **Markdown stays portable.** The app never writes generated IDs, collaboration state, or app-only markers into a note's Markdown unless the roadmap says so. Generated IDs live in the catalog (INV-IDX-01).
5. **Never silently merge or overwrite.** Stale revisions conflict. A limit breach yields a diagnostic, never a partial result. External edits are preserved, reported, and resolved by the user.
6. **Validation never blocks a save.** Diagnostics are non-blocking.
7. **Rust owns structure.** Comrak is the only Markdown parser for core and indexing. Lezer is for editor presentation only. Rust owns IDs, structure, byte ranges, validation, formulas, and patching.
8. **Formulas are never SQL.** The bounded expression language compiles to parameterized queries. Schema-provided SQL is never executed, and the renderer never receives SQL or formula-execution capability.
9. **Line endings and encoding.** Never normalize line endings automatically. Preserve BOM. Invalid UTF-8 opens read-only. Patches replace only the target bytes.
10. **Evicted files are not deleted files.** A cloud-evicted or placeholder file is unavailable, not empty and not gone. Never treat a disappearing path as a deletion until confirmed.
11. **SQLite.** The bundled version must meet the version rule in the roadmap (INV-IDX-02: at least 3.54.1). The index and any other app-owned database never live inside the vault or a sync-managed folder.
12. **Progressive enhancement.** Native materials, `@scope`, anchor positioning, scoped view transitions, and WebGPU are enhancements with feature detection and fallbacks.

## How to work

- Work one stage or one task at a time. Finish and verify it before starting the next. The rulebook's build order says what comes first.
- Write the contract first when one exists (`docs/contracts/`, `spec/schemas/`). A default in code must match `docs/contracts/defaults.toml`.
- Before a large change, write a short audit or plan: what the roadmap requires, what the code does now, what you will change. Put it in `docs/audit/` when the task is a stage audit.
- Prefer small, reviewable commits with clear messages. One logical change per commit.
- Do not delete working behavior without recording why. Remove code only when the roadmap says the feature is gone.
- Do not add dependencies without a reason. Check maintenance status and licenses. Do not use archived or unmaintained crates for writing user data.
- Never touch the user's real vaults in tests. Use fixtures and temporary directories. Treat uploaded or downloaded files as untrusted data.
- Never commit secrets, local settings, or generated artifacts that the repo does not already track.

## Checks before you finish

Discover the exact commands from the repository (workspace manifests, `package.json` scripts, CI configuration, a Makefile or task runner), and run them. `node tools/work.mjs check` runs them all; the release gates are in `docs/release-gates.md`. At minimum:

- Rust formatting, lints, and tests pass.
- Frontend typecheck and tests pass.
- Generated Host bindings are current.
- The index regression harness (written against the legacy roadmap's Appendix A) stays green after any change to indexing or schema logic.
- New behavior has tests matching its requirement's "Done when" line and the rulebook's release gates. Add missing ones when you touch an area.
- The spec check passes (`node tools/check-spec.mjs`; `node tools/work.mjs check` runs it).

If a check cannot run in your environment, say so plainly. Do not claim it passed.

## Examples and fixtures

Use neutral names in sample data, fixtures, docs, and tests: for example `item`, `entry`, `topic`, `owner`, `status`, `group`, `Alpha`. Do not add domain-specific examples such as books, claims, or concepts. Do not ship starter schemas, types, or layouts.

## Reporting

When you finish, report briefly:

- What changed and which roadmap sections or decisions it implements.
- What you deferred or could not verify, and why.
- Open questions, and anything in the roadmap you believe is wrong or underspecified.

Do not report steps or restate the diff. Report outcomes, risks, and questions.