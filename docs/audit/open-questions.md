# Open questions

Roadmap ambiguities that affect implementation. An item is open only when the
roadmap and the user's decisions do not settle it. Provider and platform
measurements are tracked separately in `docs/spikes/`; an unmeasured row is not
a passing result.

## Decision needed

Two questions from wiring extensions into the desktop app (W4, D128):

- **Patch op fields.** `5.5` names the four op kinds but not their fields. The app
  accepts `{ "kind", "block_id"?, "key"?, "value"? }`: no `block_id` means the
  file's front matter, and `task.toggle` needs `block_id` and must be the only op in
  its patch.
- **What enabling covers.** The enabled set holds extension IDs, so a sync that
  replaces an enabled extension's module runs the new code without asking. Should
  enabling be tied to the module's hash?

No other roadmap decisions remain open. D119 conflict reports are stored beside the returning device's local state outside the vault; the report remains until explicitly removed, and anchored history is carried in one catalog registration event.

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
- **W1 — serialized layout shape:** layouts use `format`, `id`, optional
  `name`, and `root`; recursive nodes have `id` and `type`, split children
  carry weights, and tabs contain identified panels. Unknown members survive
  rewrites, unknown node types become placeholders, and active tabs remain
  device-local.
- **D88/D89 — panel bindings:** panel fields depend on `kind`. Global panels do
  not need a source or scope; editors and records follow focus or target a note;
  view panels require a source and may follow focus; canvases name a saved view.
  Omitted IDs are deterministic from layout ID, tree path, and kind; omitted
  names use a built-in label or the referenced view's name.
- **D90/D91 — tree views:** render each note once at its shallowest depth under
  its first deterministic parent, omit repeated and cyclic edges, and expose
  other parents with an “also under” marker and inspector list. A tree panel
  follows focus and defaults its missing source to `{ "focus": true }`.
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
  source, `follow_focus`, target, or view, never sync, and are removed by Reset columns. A changed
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

- After the current W3 changes, `sh tools/graph-refresh.sh` refreshed the local
  graph (6,466 nodes, 16,721 edges, 260 communities, zero model tokens). The
  full `CARGO_NET_OFFLINE=true node tools/work.mjs check` passed with 405 Rust
  tests, clean Clippy, current Host bindings and types, 396 UI tests, and the
  Appendix A regression oracle included in the Rust suite.
