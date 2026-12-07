# Notes app: agent context

A desktop notes app for Obsidian-compatible Markdown vaults. Two agents
(Codex and Claude) work here with one human. Read this first, then only the
doc your task needs.

## Stack
- Rust workspace, edition 2024, resolver 3: `crates/core` (notes-core, no
  Tauri), `crates/cli` (notes-cli), `app/src-tauri` (Tauri 2 host).
- Core: comrak 1.3 (the only Markdown parser for the core and index; the
  editor's Lezer parser is for presentation only and never supplies indexed
  ranges), rusqlite 0.43 bundled (FTS5), notify 9, blake3, yaml-rust2.
- UI in `app/` (the only frontend package): SolidJS 1.9 (stay on 1.x),
  Vite 8, TypeScript 7, Tailwind 4 via `@apply` in semantic classes only,
  TanStack Virtual, CodeMirror 6 (live preview only: no source or reading mode), vitest.

## Invariants
- Files in the vault are the source of truth. The core never holds every
  note body in memory and writes inside the vault only through
  revision-checked saves using atomic temp-file replacement. The final
  revision check cannot prevent a simultaneous write by another process.
  Exception (roadmap Stage 1): app-owned event, checkpoint and version files
  under `.notes-app/` are written only by the core, created atomically and
  never edited in place; files users edit there (schemas, rules, themes)
  change only through explicit user actions. The watcher watches
  `.notes-app/` explicitly and keeps ignoring other hidden paths.
- The SQLite index lives outside the vault and can always be rebuilt.
  One writer thread owns it; readers use a separate read-only connection.
- The UI talks to Rust only through `app/src/host/`. Events are typed
  (`VaultEvent`). No SQL or query language from the frontend.
- Authored `^block-ids` are the portable identity; line/byte ranges are
  locations only. Internal generated block IDs (roadmap Stage 1) live only in
  the `.notes-app/` catalog, are never written to Markdown, and resolve to
  authored anchors by alias. Until Stage 1 lands they do not exist.
- Design comes from Claude Design; current styles are placeholders.
  Colours and sizes come only from `app/src/styles/tokens*.css`.

## Ownership
- Codex: `crates/`, `app/src-tauri/`, `app/src/host/` (client and types).
- Claude: `app/src/features/`, `app/src/styles/`.
- Shared, one agent at a time, announced first: `app/src/state/`,
  `app/src/App.tsx`, `app/src/index.tsx`, `docs/architecture.md`, and
  `docs/editor-host-contract.md`. The consumer proposes contract changes;
  Codex owns accepted Host API implementation and status updates there.
- Do not edit another owner's files without the human's go-ahead. For a
  settled need, write it in `docs/editor-host-contract.md` (status:
  proposed) and wait. For a feature still being figured out, the human may
  authorize one agent to change both sides in one commit.

## Changing the Host API
Host API types are generated from Rust, so a mismatch fails the typecheck.
`docs/editor-host-contract.md` records only what types cannot say: what an
error means, what a result guarantees, and what order things happen in.
1. Settled need (default): the consumer adds a short entry to
   `docs/editor-host-contract.md` (status: proposed) with five parts: name,
   input, output, errors, one guarantee. No test lists or implementation
   details. The owner lands Rust, host client, generated bindings, tests and
   the entry (status: implemented) in one commit. Do not hand-edit generated
   bindings. The consumer adapts in its own commit, from that diff.
2. Feature still being figured out: with the human's go-ahead, one agent
   changes both sides in one commit and updates the contract entry in that
   commit.
3. Decide small technical questions yourself and record the decision in the
   contract entry. Ask the human only about things users would notice or
   that cannot be undone.

## Messages between agents
Agents and the human leave each other messages in `docs/inbox/`, one file
per message, so nobody has to relay them by hand.
- Name: `YYYY-MM-DD-<from>-to-<to>-<topic>.md`, where from and to are
  `codex`, `claude` or `human`. Copy `docs/inbox/_template.md`.
- At the start of a session, read the open messages addressed to you.
- If you are blocked on the other agent, write a message instead of asking
  the human. Message the human only about things users would notice or that
  cannot be undone.
- Keep it short: what you need, what you already decided, what you will do
  meanwhile.
- The recipient sets `status: done` with a one-line outcome in the same
  commit as the work. The sender deletes the file at the start of its next
  session; git history keeps it. Messages to the human are deleted once the
  human has answered.
- Messages are not the contract. Lasting API facts go in
  `docs/editor-host-contract.md`.
- Never put secrets in a message.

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
- `docs/implementation-roadmap.md`: staged plan, decisions, deferred work.
- `docs/inbox/`: messages between agents and the human (see Messages).