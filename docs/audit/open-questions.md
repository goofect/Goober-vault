# Open questions

Roadmap ambiguities that affect implementation. An item is open only when the
roadmap and the user's decisions do not settle it. Provider and platform
measurements are tracked separately in `docs/spikes/`; an unmeasured row is not
a passing result.

## Resolved decisions

- **D70 — placement across scopes:** block `frontmatter` and file `inline` are
  unrepresentable. Show a non-blocking declaration diagnostic, refuse
  structured writes to that combination, and leave existing text untouched.
- **D71 — values seen by `nearest`:** read only the candidate note's file-root
  effective value: authored Markdown, app, derived, or virtual mirror. Ignore
  block values and seed defaults. If the file-root value is duplicated or has
  a storage conflict, report the candidate note and keep walking. Same-distance
  conflicts and cycle checks still apply.
- **D73 — design reference:** use the Workbench only for workspace and layout.
  The roadmap defines other screens. The absent Milestone 1 Frames artifact is
  not a blocker; Workbench `when` rules and layout JSON names are proposals.
- **D74 — shape-condition diagnostic count:** exclude shape diagnostics only
  while evaluating `requires_if`; keep them in views, formulas, and guards.
- **D75 — migrations and constructors:** migrations belong to W5 and
  constructors to W1; neither is Stage 2 closeout.
- **D76 — Appendix A harness:** the Rust full-and-incremental cache/view oracle
  is the required harness. The stale `work/test_schema.py` reference has been
  removed from the roadmap.
- **Q4 — legacy path-keyed app values:** resolved. D72 was withdrawn because
  the app has never shipped and no vault or database contains values from the
  old model. There is no migration or recovery UI; D52 entity-ID storage is
  the only app-value model.
- **D67/D77 — invalid writable vault identity:** preserve an invalid or
  unwritable `.notes-app/vault.json` and refuse writable open. D66 read-only
  open uses a fresh random vault ID in memory only; it is never path-derived
  or persisted. The read-only banner names the cause and offers explicit
  backup/recreation. The invalid file is preserved until that action.
- **D81 — serialized layout shape:** layouts use `format`, `id`, optional
  `name`, and `root`; recursive nodes have `id` and `type`, split children
  carry weights, and tabs contain identified panels. Unknown members survive
  rewrites, unknown node types become placeholders, and active tabs remain
  device-local.
- **D82 — list item controls:** inspector data exposes the declared item schema
  and scalar-versus-list relation cardinality. Supported items use their typed
  controls, untouched items retain their source text, and unsupported item
  schemas stay read-only with an “Edit in source” action.

## Remaining external measurements

These decisions do not permit unmeasured provider or platform behavior to be
assumed. See the relevant ledger for each result.

- D40/D51 provider round trips need real iCloud Drive, Dropbox, OneDrive,
  Google Drive, and Syncthing folders, with second-device runs where listed.
- D47/D50/D65 placeholder and network-drive checks need the respective provider
  states and Windows/Linux targets. The current checkout is running on macOS.
- Stage 4 §7.1 has a macOS measurement, but real IME interaction and Windows
  and Linux WebView runs remain unmeasured in `docs/spikes/stage-4-editor.md`.

## Tooling

- The repository updater `sh tools/graph-refresh.sh` completed with zero model
  tokens and refreshed `graphify-out/graph.json`. Two attempts to reload the
  Graphify MCP process with that graph returned no JSON-RPC response frames;
  both checks ended with `StopIteration` while looking for the initialize,
  tools/list, and query responses. The project CLI is available for graph
  queries; the MCP connection was not confirmed in this session.

## W1 implementation question

- **Panel `source` and `scope` in Appendix B:** D81 says each panel has both
  members, but the current Appendix B example omits `scope` on some panels and
  `source` on another. Options: (A) require both exactly as D81 states and treat
  those example rows as incomplete; (B) allow omissions with implicit defaults,
  which the roadmap does not define; or (C) leave those panels as placeholders
  until the example is corrected. Recommendation: A; it follows D81 and avoids
  adding kind-specific defaults. This question concerns the example's
  conformance; the implementation must not synthesize missing values.
