# Open questions

Roadmap ambiguities that affect implementation. An item is open only when the
roadmap and the user's decisions do not settle it. Provider and platform
measurements are tracked separately in `docs/spikes/`; an unmeasured row is not
a passing result.

## Decision needed

- **D31 panel source and scope encodings:** D31 names the source and scope
  categories, but does not define their JSON values. The examples mix the
  string `focus` with objects such as `{ "folder": "/" }` and
  `{ "links_to": "focus" }`; the pinned target has no representation. Options:
  (A) tagged objects for every source and scope, (B) retain the example's
  string-or-selector-object sources and string scopes, with a pinned scope
  object carrying a note catalog entity ID, or (C) reuse `SavedViewSource` for
  all panel sources. Recommendation: B, because it follows the existing layout
  examples and keeps the saved-view ID as an explicit selector without adding a
  second query language. A catalog entity ID lets a pinned target survive an
  in-app rename. The current renderer only handles a `view` source ID and
  `follows_focus` or `whole_vault` scopes; in-memory list/table sources are
  deferred until the values can be validated without guessing.
- **D31 tree views with multiple parents:** tree views follow a declared
  predicate and direction from the focused note, but the roadmap does not say
  how to display a note reachable through more than one parent, or how to show
  non-tree edges in a cyclic relation set. Options: (A) render each note once
  under its first parent in deterministic query order and stop revisiting it;
  (B) render one item per parent path and stop only cyclic paths, which can
  duplicate notes and grow the visible tree; or (C) report ambiguous structure
  and leave multiply-parent notes out of the tree. Recommendation: A, because
  it keeps one stable focus target per note and bounds the hierarchy to the
  query result. The current renderer uses A provisionally and has a cycle test;
  whether extra parent edges need a separate visible cue remains undecided.
- **D31 tree root and panel scope:** the saved-view runner requires a focused
  note for tree views, while D31 also permits `pinned` and `whole_vault` panel
  scopes. The roadmap does not say which note roots a tree outside a
  follows-focus panel. Options: (A) allow tree views only in follows-focus
  panels; (B) use the active editor note as the root while keeping the panel's
  broader data scope; or (C) add an explicit root note ID to the panel
  declaration. Recommendation: A until a fixed-root representation is
  specified; it avoids treating the current editor focus as a hidden panel
  setting. The current renderer follows A and reports unsupported scopes.
- **D81 layout file size limit:** the roadmap requires layout files to load and
  unreadable nodes to degrade safely, but it does not set a maximum file size.
  Options: (A) cap layout JSON at 1 MiB and report oversized files, (B) choose a
  larger fixed cap, or (C) impose no cap. Recommendation: A, because layouts
  describe a small panel tree and a bound limits memory use for malformed or
  untrusted files. The current registry reader applies A and has an oversized
  file test; that behavior remains decision-needed until accepted.
- **D81 invalid weight normalization:** an invalid child weight “takes an equal
  share,” but the roadmap does not say how that interacts with valid ratios in
  the same split. Options: (A) substitute weight 1 for each invalid child,
  then normalize all weights; (B) give invalid children equal fractions and
  scale valid ratios into the remaining space; (C) use equal shares for all
  children if any weight is invalid. Recommendation: A, which preserves valid
  ratios and gives each malformed child one neutral unit.
- **D31 initial active layout:** active layout selection is device-local, but
  the roadmap does not say what to show when the local selection is empty or
  points to a missing file, especially when several layouts are declared.
  Options: (A) keep the in-code fallback until the person selects a layout;
  (B) choose the first layout by ID; (C) add a declared default-layout setting.
  Recommendation: A, which avoids silently selecting an arbitrary user layout
  and adds no built-in layout name.
- **D33 transition batches across storage:** transitions require one
  revision-checked patch, while Markdown values use note revisions and app values
  use catalog heads. The roadmap does not define atomicity for batches that touch
  both stores. Options: (A) allow transition batches only for Markdown fields;
  (B) build a cross-store journaled transaction; (C) allow a batch only when all
  participating fields share one storage, with a revision-checked Markdown
  patch or an atomic catalog event batch, and leave mixed-storage batches
  disabled. Recommendation: C, because it preserves one storage authority per
  edit and avoids inventing recovery behavior for a partial cross-store write.
  Current UI batches typed Markdown scalar and list inputs and keeps app-input
  and mixed-store batches disabled; atomic catalog batches remain unimplemented
  pending this decision.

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
- **D81 — panel `source` and `scope` (user chose option A):** both members are
  required; no kind-specific defaults are inferred. Incomplete panel entries
  become placeholders with diagnostics. The current Appendix B example still
  omits `scope` on three panels and `source` on one, despite D81 saying the
  example was updated. The implementation follows D81 and preserves those
  entries as placeholders until the roadmap example is corrected.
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
