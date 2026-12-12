# Open questions

Roadmap ambiguities that affect implementation. An item is open only when the
roadmap and the user's decisions do not settle it. Provider and platform
measurements are tracked separately in `docs/spikes/`; an unmeasured row is not
a passing result.

## Decision needed

- **D119 — conflict report locality and retention.** “Local conflict report” does not name a storage location or say when the report may be cleared. `Catalog::open` currently writes `restore-*.json` under `.notes-app/catalog/conflicts/`, which is synced with the vault. Options: (1) keep it there so every device can inspect it; (2) store it in the returning device's per-vault app-data directory outside the vault, with an explicit action to clear it after review. Recommend option 2: unpublished events should stay device-local, and the report should remain available until a person clears it after anchored identities and aliases have been reconciled. The reconciliation must be retryable after a crash without duplicating events.

Provider, platform, and performance measurements remain separate; an
unmeasured row is not a passing result.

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
- **D88/D89 — panel source and scope:** every panel requires a source and a
  scope. Sources are `focus` or selector objects for `folder`, `tag`, `view`,
  `links_to`, or `links_from`; scopes are `follows_focus`, `whole_vault`, or a
  pinned note entity ID. The scope supplies the reference note; sources contain
  no expressions.
- **D90/D91 — tree views:** render each note once at its shallowest depth under
  its first deterministic parent, omit repeated and cyclic edges, and expose
  other parents with an “also under” marker and inspector list. The panel
  reference note roots the tree; whole-vault tree panels are invalid.
- **D92/D93 — layout limits and weights:** files over 1 MiB or over 32 nested
  levels are unreadable without truncation. An invalid weight uses the mean of
  valid sibling weights; if none are valid, children share equally.
- **D94 — initial layout:** use the fallback by default, select a sole declared
  layout automatically, and keep the fallback with a prompt when several are
  present.
- **D95 — transition batches:** write all app keys for one entity in one
  `property.set` event checked against each key's heads. Markdown remains one
  revision-checked patch; mixed-storage transitions stay disabled and name the
  differing fields.
- **D96/D97 — intrinsic view fields:** `name`, `path`, and `modified` are the
  only intrinsic fields. Lists show `name`; tables show the three intrinsic
  fields plus up to four properties shared by one matching schema, required
  fields first and excluding object-valued types. Views sort by name then path.
  `modified` is filesystem mtime in UTC milliseconds, read-only, and not a
  claim about last content edit; there is no `created` field.
- **D99 — view blocks:** a `view` fence contains a saved view ID or an inline
  spec using `kind` and `source`; D96 supplies omitted defaults. Live Preview,
  mirrors, and hover behavior follow D99 and remain subject to the Stage 4
  synchronization spike gate where required.
- **D100 — per-panel local state:** columns and sorting persist in per-vault
  workspace state keyed by layout ID and panel/node ID, carry a hash of kind,
  source, and scope, never sync, and are removed by Reset columns. A changed
  declaration or missing layout/node discards its saved entry.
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

- The Graphify MCP connection is answering queries. After code changes,
  `sh tools/graph-refresh.sh` refreshed the local graph (5,338 nodes, 13,603
  edges, zero model tokens). Queries found the new `AppPropertyWrite` binding
  and the transition code paths. Graph results were treated as hints and
  confirmed against source and focused tests.
