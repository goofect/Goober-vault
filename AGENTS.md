# Notes app: agent context

A desktop notes app for Obsidian-compatible Markdown vaults. Two agents
(Codex and Claude) work here with one human. Read this first, then only the
doc your task needs.

## Stack
- Rust workspace, edition 2024, resolver 3: `crates/core` (notes-core, no
  Tauri), `crates/cli` (notes-cli), `app/src-tauri` (Tauri 2 host).
- Core: comrak 1.3 (the only Markdown parser), rusqlite 0.43 bundled
  (FTS5), notify 9, blake3, yaml-rust2.
- UI in `app/` (the only frontend package): SolidJS 1.9 (stay on 1.x),
  Vite 8, TypeScript 7, Tailwind 4 via `@apply` in semantic classes only,
  TanStack Virtual, CodeMirror 6 (live preview only: no source or reading mode), vitest.

## Invariants
- Files in the vault are the source of truth. The core never holds every
  note body in memory and writes inside the vault only through
  revision-checked saves using atomic temp-file replacement. The final
  revision check cannot prevent a simultaneous write by another process.
- The SQLite index lives outside the vault and can always be rebuilt.
  One writer thread owns it; readers use a separate read-only connection.
- The UI talks to Rust only through `app/src/host/`. Events are typed
  (`VaultEvent`). No SQL or query language from the frontend.
- Authored `^block-ids` are identity; line/byte ranges are locations.
- Design comes from Claude Design; current styles are placeholders.
  Colours and sizes come only from `app/src/styles/tokens*.css`.

## Ownership
- Codex: `crates/`, `app/src-tauri/`, `app/src/host/` (client and types).
- Claude: `app/src/features/`, `app/src/styles/`.
- Shared, one agent at a time, announced first: `app/src/state/`,
  `app/src/App.tsx`, `app/src/index.tsx`, `docs/architecture.md`, and
  `docs/editor-host-contract.md`. The consumer proposes contract changes;
  Codex owns accepted Host API implementation and status updates there.
- Do not edit another owner's files. Write the need in
  `docs/editor-host-contract.md` (status: proposed) and wait.

## Changing the Host API
1. Consumer proposes it in `docs/editor-host-contract.md`.
2. Owner lands Rust, host client, generated bindings, tests and the doc
   (status: implemented) in one commit. Do not hand-edit generated bindings.
3. Consumer adapts in its own commit, from that diff.

## Verify before handing over
```
cargo test --workspace
cargo clippy --workspace -- -D warnings
cd app && npm run typecheck && npm test
```

Speed and size budgets (run before handing over work that touches indexing or the
bundle): `cargo test --release -p notes-core --test budgets -- --nocapture` and
`cd app && npm run budget`. Syntax rules shared by both parsers: `docs/obsidian-syntax.md`.

Regenerate Host API types with `cargo run -p notes-app --example export_host_bindings`.
The Host API binding test fails if the checked-in output is stale or a serialized
64-bit integer is emitted as `bigint`.
Report failures only. Commit small, one concern per commit.

## Docs
- `docs/architecture.md`: crates, index, session, events.
- `docs/save-contract.md`: revisions, conflicts, external changes.
- `docs/editor-host-contract.md`: editor needs and open requests.
- `docs/development.md`: setup, commands, deferred libraries.
