# Open questions

Roadmap ambiguities that affect implementation. An item is open only when the
roadmap and the user's decisions do not settle it. Provider and platform
measurements are tracked separately in `docs/spikes/`; an unmeasured row is not
a passing result.

## Resolved by D67 and D70–D76, plus the Q4 withdrawal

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
- **D67 — invalid writable vault identity:** preserve an invalid or unwritable
  `.notes-app/vault.json` and refuse writable open. D66 read-only open remains
  available, uses only an in-memory path key when no usable ID exists, and
  reports invalid identity content without writing.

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

## W1 verification

- **Backlink active descendant outside the virtual range:** two JSDOM runs of
  the 10,000-row End-key case failed because the active treeitem was absent
  from the mounted DOM. Options: (A) add a deterministic virtualizer scroll
  harness and verify its range extractor, or (B) run a browser-level test that
  moves to the far row and verifies `aria-activedescendant` and scrolling.
  Recommendation: keep the W1 row partial and verify this in a real browser;
  the JSDOM coverage currently verifies bounded rows and keyboard navigation
  among visible rows only.

## W1 implementation question

- **Serialized recursive layout shape in §8:** the roadmap requires split nodes
  with direction and relative child weights, tab nodes holding panels, and
  panels with kind, source, and scope, but does not define the JSON member names
  or split-child representation. The Workbench names are proposals under D73.
  Options: (A) add a minimal format using `type`, `children`, `weight`, and
  `panels`; (B) use `split`/`tabs` as node keys with panel arrays; (C) defer
  serialization and layout restore until the persisted shape is decided.
  Recommendation: A, since it maps the roadmap terms directly and can be
  versioned before any data ships. Keep recursive layout loading and saving
  unimplemented until this format is approved.

- **Array item controls in §5.3:** the inspector response carries a collection
  value type but omits array item type and item enum details; schema parsing
  records relation presence without distinguishing a scalar link from a
  link-valued list. Options: (A) treat every list item as text, which can
  change non-text values; (B) expose the declared `items` schema and render
  type-aware list controls, including fuzzy note selection for link items; or
  (C) expose a raw JSON editor. Recommendation: B, because it follows the
  declared schema and preserves item types. Keep list/link controls partial
  until that contract is available.

## W1 anchor fallback verification

- **One-open completion rectangle fallback:** the first JSDOM harness could
  not find a rendered `.cm-cursor-primary`; the second spied on
  `EditorView.coordsAtPos`, but observed zero calls after the completion popup
  opened and was repositioned. The attempted fallback hook was removed, and
  native WebView placement remains unmeasured. Options: (A) verify the tooltip
  lifecycle in a browser-level harness and then reintroduce the one-read
  fallback, or (B) keep CodeMirror's measured default and leave the roadmap
  requirement partial. Recommendation: A, because §8 explicitly requires a
  one-open rectangle fallback.
