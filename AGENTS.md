# AGENTS.md

Instructions for coding agents (Codex, Claude, or any other) working in this repository.

## What this project is

A desktop notes app for Obsidian-compatible Markdown vaults.

- Core in Rust. Desktop shell in Tauri. UI in SolidJS with CodeMirror 6.
- Markdown files are the portable source of truth. App-owned durable state lives in `.notes-app/` inside the vault. A SQLite index is derived, per user, stored outside the vault, and always rebuildable.
- The goal is an app with no built-in note types, property names, predicates, views, or layouts. Users declare all of them in files.

## Source of truth

`docs/implementation-roadmap.md` is the spec. Read the parts relevant to your task before changing code: the architecture invariants (section 2), the stage you are working in, the test plan (section 10), and the decision log (D1 onward).

- Do not edit the roadmap unless the task is explicitly to update it. If you think it is wrong, unclear, or contradicts the code, say so in your report and ask.
- When the roadmap is silent or ambiguous, do not guess. Record the question and continue with the parts that are clear.
- The roadmap wins over the build playbook and the audits (D101). If they disagree, report the difference instead of choosing.
- The format of every declared file is fixed by its JSON Schema in `spec/schemas/` and by the roadmap section that describes it (D117).
- Anything marked "proposed", "spike-gated", or "deferred" is not approved to build. Build only the spike harness or reader support the roadmap names, and report results. Do not invent results.

## Architecture rules you must not break

1. **Declare, don't hardcode (invariant 10, D25).** No code names a note type, property, predicate, view, panel, or layout. These come from files in `.notes-app/`. Code supplies primitives only: value types, the expression grammar, view kinds, the patch path, a minimal fallback layout and keymap, the task-status fallback, and the interop keys `tags` and `aliases`. W3's unknown-property warning also recognizes the key vocabulary listed in roadmap §8.9; that vocabulary does not create starter schemas or declared fields. Deleting every declared file must still leave a working app. Theme choice and block morphing are declared bindings (D113, D114); there is no `theme` or `view` property.
2. **No modes.** There are no built-in workspace modes (D8).
3. **App state lives in `.notes-app/`.** There is no `.vault/` directory (D2).
4. **Markdown stays portable.** The app never writes generated IDs, collaboration state, or app-only markers into a note's Markdown unless the roadmap says so. Generated IDs live in the catalog (D1, D4).
   App-only note values use the note catalog entity ID (D52); resolve a current file path to that ID before catalog reads or writes.
5. **Never silently merge or overwrite.** Stale revisions conflict. A limit breach yields a diagnostic, never a partial result. External edits are preserved, reported, and resolved by the user.
6. **Validation never blocks a save.** Diagnostics are non-blocking.
7. **Rust owns structure.** Comrak is the only Markdown parser for core and indexing. Lezer is for editor presentation only. Rust owns IDs, structure, byte ranges, validation, formulas, and patching.
8. **Formulas are never SQL.** The bounded expression language compiles to parameterized queries. Schema-provided SQL is never executed, and the renderer never receives SQL or formula-execution capability.
9. **Line endings and encoding.** Never normalize line endings automatically. Preserve BOM. Invalid UTF-8 opens read-only. Patches replace only the target bytes.
10. **Evicted files are not deleted files.** A cloud-evicted or placeholder file is unavailable, not empty and not gone. Never treat a disappearing path as a deletion until confirmed.
11. **SQLite.** The bundled version must meet the floor in the roadmap (D45). The index and any other app-owned database never live inside the vault or a sync-managed folder.
12. **Progressive enhancement.** Native materials, `@scope`, anchor positioning, scoped view transitions, and WebGPU are enhancements with feature detection and fallbacks.

## How to work

- Work one stage or one task at a time. Finish and verify it before starting the next.
- Before a large change, write a short audit or plan: what the roadmap requires, what the code does now, what you will change. Put it in `docs/audit/` when the task is a stage audit.
- Prefer small, reviewable commits with clear messages. One logical change per commit.
- Start each slice on a new branch from the latest `main`, open a pull request, and merge it once CI is green. Do not start a branch from another unmerged branch.
- **Changing a declared file format.** Changing how a `.notes-app/` file (or `sync.json`) is written needs a decision in the roadmap first. Then change the roadmap's description, its schema in `spec/schemas/`, the Appendix B example, the parser, and every test and fixture that writes the file (find them with `git grep`) in one commit.
- Do not delete working behavior without recording why. Remove code only when the roadmap says the feature is gone.
- Do not add dependencies without a reason. Check maintenance status and licenses. Do not use archived or unmaintained crates for writing user data.
- Never touch the user's real vaults in tests. Use fixtures and temporary directories. Treat uploaded or downloaded files as untrusted data.
- Never commit secrets, local settings, or generated artifacts that the repo does not already track.

## Local code graph

Use the local graph for dependency lookups before changing a module: `graphify query`, `graphify explain`, or `graphify path`. Treat graph results as hints and confirm them in source. After a code batch, run `sh tools/graph-refresh.sh`; it refreshes the code and documentation graph without model calls. The generated `graphify-out/` directory is ignored and must not be committed.

## Checks before you finish

Discover the exact commands from the repository (workspace manifests, `package.json` scripts, CI configuration, a Makefile or task runner), and run them. At minimum:

- Rust formatting, lints, and tests pass.
- Frontend typecheck and tests pass.
- Generated Host bindings are current.
- The Appendix A regression harness stays green after any change to indexing or schema logic.
- New behavior has tests matching the roadmap's test plan (section 10). Add missing ones when you touch an area.

Run the full check (`node tools/work.mjs check`, not `--quick`) before you push, and push only when it passes. Every Appendix B example and declared-file fixture must validate against its schema (D117).

If a check cannot run in your environment, say so plainly. Do not claim it passed.

## Examples and fixtures

Use neutral names in sample data, fixtures, docs, and tests: for example `item`, `entry`, `topic`, `owner`, `status`, `group`, `Alpha`. Do not add domain-specific examples such as books, claims, or concepts. Do not ship starter schemas, types, or layouts.

## Reporting

When you finish, report briefly:

- What changed and which roadmap sections or decisions it implements.
- What you deferred or could not verify, and why.
- Open questions, and anything in the roadmap you believe is wrong or underspecified.

Do not report steps or restate the diff. Report outcomes, risks, and questions.
