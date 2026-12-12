# W1 panel descriptors audit

## Roadmap requirements

W1 declares the built-in panel kinds `editor`, `file_tree`, `record`, `list`,
`table`, `board`, `tree`, `graph`, `diagnostics`, `conflicts`, and `canvas`.
Vault-global panels need no source or scope. Editor and record panels bind to
focus or an explicit note target. View panels require a source and can follow
focus. Canvas panels name a view. Panel IDs and names may be omitted; IDs must
remain deterministic for device-local workspace state, and names use a built-in
label or the referenced saved view's name.

The conflicts panel lists unresolved catalog property/schema heads and sync
conflict copies, and exposes three-way comparison for conflicted live editor
sessions. Layout JSON is discriminated by `kind`; unknown members remain
preserved, while invalid panel descriptors become diagnostic placeholders.

## Baseline

The prior layout schema and parser used generic `source` and `scope` fields and
the older `note` and `view` panel names. The Problems panel work already
provided workspace diagnostics, but the global panel bindings and identity
defaults still needed the kind-specific layout contract.

## Changes

1. Replace the schema's panel definition with kind-specific variants and make
   `id`/`name` optional.
2. Parse those variants into a typed Rust union, synthesize stable IDs and
   default names, resolve saved-view names, and preserve raw JSON.
3. Project the variants into workspace renderers and update panel movement and
   device-local state hashing.
4. Aggregate catalog, schema, and sync-copy conflicts for the global Conflicts
   panel, with three-way comparisons for dirty editor sessions.
5. Update the roadmap, Appendix B, fixtures, parser tests, and schema tests in
   the same format-change slice.

## Verification

- `cargo fmt --all` completed successfully.
- `CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/private/tmp/goober-w1-standalone/target node tools/work.mjs check`
  passed: 402 Rust tests, clippy, typecheck, and 403 UI tests.
- `sh tools/graph-refresh.sh` passed: 6,384 nodes and 15,500 edges.
- The focused panel-movement suite passed: 9 tests.
- `git diff --check` and `git diff --cached --check` passed.
