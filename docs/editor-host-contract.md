# Editor ↔ host contract (live preview)

Code: `app/src/features/editor/`. The editor calls the host only through `EditorBackend`
(`contract.ts`), which `hostBackend` maps onto the existing Host API:

| Editor needs | Host API (as implemented) |
| --- | --- |
| `read(path)` | `host.noteRead` → `NoteSource { path, text, revision, lossy }` |
| `save(path, text, base)` | `host.noteSave` → `SaveOutcome` (`saved { revision }` \| `conflict { disk }`) |
| `check(path, base)` | `host.noteCheck` → `NoteState` (`unchanged` \| `changed { disk }` \| `missing`) |
| image attachment URL | `host.linkResolve` → vault-relative `LinkTarget.path`; `host.assetUrl(path)` → current-vault image URL |
| vault events | `file_changed`, `note_saved`, `file_removed`, `file_renamed`, `file_created` |

## Editor behaviour this relies on

- **Base revision.** Every save sends the revision the buffer was last loaded or saved as.
  The host refuses it when the disk differs; the editor never retries by itself.
- **One save at a time.** Requests during a save coalesce into one follow-up. Edits made
  during a save keep the buffer dirty.
- **Autosave, never a prompt.** Saves 1.5 s after the last edit, and no later than 5 s
  after the first unsaved one when typing does not pause; also when the editor or the
  window loses focus, on Mod-S, and when leaving the note. No autosave while in
  conflict, read-only, or loading. Nothing ever asks "save changes?".
- **Text that cannot be saved is kept, not asked about.** While an open note is in
  conflict or removed, or its save failed, its text is written through `draftPut` 1.5 s
  after the last edit and no later than 5 s after the first, so a crash does not take it;
  the copy is deleted once the text is saved or discarded. Leaving a note in conflict
  parks its text through `draftPut`; the status bar lists it under *Not saved*, and
  reopening the note restores it as a conflict (never saved without a choice). The UI
  deletes the stored copy only after the text is restored, discarded, or saved.
- **External change, clean buffer:** reloaded silently (cursor kept, not added to undo).
- **External change, dirty buffer:** conflict. Nothing is overwritten. The person chooses:
  *Use the disk version* (discard theirs), *Keep mine and overwrite* (save with the
  current disk revision as base), or *Compare* (disk text shown beside theirs).
  An embedded note (`![[note]]`) says so inside the embed, with a button that opens the
  note, where the choice is made; a failed save is said the same way.
- **Own-save echo:** events for the note that arrive during a save are held until it
  settles; an event whose hash equals the new base is ignored.
- **Missed events:** the editor calls `check` when the window regains focus.
- **Deleted or moved on disk:** conflict "removed"; text is kept, *Copy my text* offered.
- **Byte-exact round trip:** the editor presents LF-normalized text, while revision-checked
  edits preserve untouched bytes, each existing line ending, and a UTF-8 BOM. New line
  breaks use the source's dominant terminator. Mixed line endings remain editable;
  `lossy` notes open read-only. LF conversion requires the explicit normalize action.

## Resolved Host decisions

1. **Missing files use `not_found`. Implemented.** An underlying I/O
   `NotFound` maps to HostError code `not_found`; a path absent from the current vault
   snapshot remains `not_in_vault`. `check` continues to return its `missing` state.
   The editor treats both HostError codes as a removed note (`NOT_FOUND_CODES`).
2. **`note_create(path, text) -> String`. Implemented (2026-12-06).** It accepts only a
   safe vault-relative Markdown path, requires the parent folder to exist, and never
   overwrites (`already_exists`). By the person's decision there is no save-as and no
   naming prompt: *New note* creates `Untitled.md` (or `Untitled 2.md`…) in the selected
   folder at once and puts the cursor in its title; editing the title renames the file.
   A removed note still keeps the *Copy my text* recovery action.
3. **`note_saved` is not emitted for every successful `note_save`.** The save result is
   authoritative. A changed save emits `note_saved` after the index observes the exact
   saved revision. A successful no-op emits no event; if another writer replaces the file
   before reconciliation, the event reports that disk change as `file_changed` instead.
   The editor can ignore a same-hash echo and must handle `file_changed` as usual.
4. **Close and quit wait for the UI's save flush. Host API implemented.** The UI registers
   `host.onCloseRequested(() => flushEditors())`. Rust intercepts native window-close and
   app-quit requests, then sends a typed close request to that handler. The host waits up
   to 15 seconds; a rejection or timeout cancels closing, leaving the app open. The guard
   is enabled only while a handler is registered. Rust owns the native close operation,
   so the UI does not need a window-close permission.
5. **Parked conflict text survives restart outside the vault. Host API implemented.** The
   per-vault app-data store exposes `draftPut(path, text)`, `draftList()`,
   `draftRead(path)`, and `draftDelete(path)`. `draftRead` does not remove the copy; the
   UI deletes it only after restoration or resolution, so a restart during restore cannot
   lose it. The store accepts safe vault-relative paths, including paths to notes that
   have since been removed.

## Integration (done)

- The note pane is live preview only: `NoteView` mounts `<Editor>`; there is no source mode and no rendered
  reading view in the UI. `note_render` is used only for `![[note]]` embeds.
- `index.tsx` sends every `VaultEvent` to `dispatchToEditors` before `handleVaultEvent`;
  the editor follows renames of the open note and reports the new path back.
- Opening another folder closes the note and awaits `flushEditors()` first.
- `index.tsx` registers `flushEditors` with `host.onCloseRequested`. A flush saves every
  open note, waits for notes just closed, and writes the text of any note still in
  conflict with `draft_put`; if a draft cannot be written it rejects, which cancels the
  close (text is never dropped).
- Drafts: a note in conflict writes `draft_put` while it is open and when it is left;
  opening a folder lists `draft_list` under *Not saved*; reopening the note reads
  `draft_read` before the note, so nothing is typed ahead of it, and restores it as a conflict; `draft_delete` runs only once that text is
  saved or discarded.
- Links: a click on a formatted `[[wikilink]]` or `[text](path)` follows it; on the line
  being edited (syntax visible) Mod-click or Mod-Enter does.
- Live preview is decorations only (`livePreview.ts`, `blocks.ts`); the text saved is
  exactly the text typed. Edits come only from deliberate clicks: a task checkbox
  (`[ ]` ↔ `[x]`, or Mod-L), Mod-B and Mod-I, and the properties panel, which rewrites only that property's lines.
- Drawn: headings, emphasis, highlight, code, links, wikilinks, tags (click: search),
  comments, footnotes, quotes, callouts, bullet/numbered/task lists (hanging indent),
  rules, tables, inline and block math (KaTeX, loaded on first use), front matter as
  properties, and `![[note]]` embeds (`link_resolve` + `note_render`, sanitised HTML).
  Images (vault and web) are drawn; note HTML goes through the Rust sanitiser.
- Files: the tree, context menu, commands and keys create notes and folders, rename
  (F2, in place, or by editing the note's title), move (drag and drop), trash and undo
  the last rename. Link, heading and block suggestions come from `linkSuggest` and
  `noteAnchors`; tag suggestions and the Tags view from `tagList`; search understands
  `#tag`, `tag:x`, `[key]` and `[key:value]`. Backlinks show under the note.

## Open request for editor integration

1. ~~**Render vault images.**~~ **Done (2026-12-06).** The editor shows images with
   `linkResolve` + `assetUrl`, with a message when one is missing or not an image. Web
   images load directly: the window's CSP allows `http:`/`https:` images (the person's
   decision); `script-src` is unchanged. Show images in `![[image.png]]` embeds and Markdown
   `![](image.png)` nodes. Image widgets should call `linkResolve` then `assetUrl` and
   handle missing or unsupported attachments. The Host serves URLs only for the active
   vault, and switching folders invalidates prior image URLs.
2. ~~Sanitise HTML fragments for live preview.~~ **Implemented (2026-12-06).** At the
   person's request the sanitiser is in Rust: `notes_core::sanitize_html` (ammonia),
   exposed as `html_sanitize(fragments) -> Vec<String>` / `host.htmlSanitize`, and used by
   `render_markdown` for embeds as well. It keeps formatting tags (`details`, `kbd`,
   `mark`, `font`, tables, media…), `class`, `id`, `data-*`, `aria-*` and inline `style`
   filtered to visual CSS properties (colour, type, spacing, borders, size, flex/grid).
   It removes scripts, `on*` handlers, `javascript:` URLs, frames, objects, forms,
   `<style>` elements and layout-escaping properties (`position`, `inset`, `z-index`).
   The editor draws HTML blocks only from the sanitised answer (the source as text if
   the host fails) and inline tag attributes only once cleaned, caching by source. The
   CSP still keeps `script-src` without `'unsafe-inline'` as a second line.

## Catalog and transfer Host API (roadmap Stage 1) — implemented

Commands (`host.*`) and events are in the generated bindings. Status: **implemented**
(Rust, host client and bindings); the renderer side is `app/src/features/catalog/`.

| Need | Host API |
| --- | --- |
| Blocks whose identity an outside edit lost, with exact candidates | `blockIdentityReviews()`; events `identity_review_updated` |
| Person says it is the same block | `blockIdentityRelink(blockId, candidateId)`; the core re-checks the candidate against the published index and refuses a stale choice |
| Person says it is not | `blockIdentityDismiss(blockId)` |
| "Sync incomplete" and competing identities | `catalogSyncStatus()`; event `catalog_sync_updated` (also sent right after `opened`) |
| Devices that share the vault | `catalogDevices()` (`is_local` marks this one); `catalogDeviceRetire(deviceId, confirmed)` refuses `confirmed = false` and the local device |
| Import another vault (source only read) | `vaultImport(source, destination)` → `ImportReport` |
| Obsidian export (Markdown only) | `vaultExportObsidian(destination)` → `ImportReport` |
| Backup of `.notes-app` with a checked manifest | `vaultBackupWorkspace(destination, options)` → `BackupReport`; destination must not exist |

UI behaviour this relies on:

- Reviews are never applied without a click on a listed candidate. A refusal (the target
  changed) is shown as an error and the list is read again.
- A save that succeeded is never turned into an error by catalog trouble; the trouble is an
  `index_failed` event.
- `pickFolder(title)` and `pickFile(title, extensions)` call the Host commands `pick_folder`
  and `pick_file`, which open the dialog and remember the choice; the title says what it is
  for. `vaultImport`, `vaultExportObsidian`, `vaultBackupWorkspace`, `vaultRestoreDrafts`,
  `canvasImport` and `extensionExport` refuse other paths with `invalid_input`.
- After a clean import the imported folder is opened; any `mismatched` file stops that and
  is shown as an error. Reports stay in the status bar until closed.
- There are no named or built-in workspace modes. Block-ID lookups
  and schema resolution are in the Stage 2 section below.

## Host implementation status

Close flushing and persistent conflict drafts are implemented and integrated in the Host
and UI. Image resolution and the Host URL endpoint are implemented: `link_resolve` can
return attachment paths, and `host.assetUrl(path)` serves supported images only from the
active vault. Switching vaults invalidates URLs from the previous vault.

Index lookups are implemented (Claude, at the person's request, 2026-12-06):
`linkSuggest(query)`, `noteAnchors(path)`, `tagList()`, `tagNotes(tag)`,
`propertyNotes(key, value?)`, `propertyKeys()` and `propertyValues(key)`. The editor uses
all but `propertyKeys`/`propertyValues` (no screen calls those two yet).

File operations are implemented (same request): `noteCreate`, `folderCreate`,
`pathRename` (with link rewriting, a recovery journal and `renameUndo`) and `pathTrash`,
all used by the file tree, commands and the editable title.

`attachmentSave(notePath, name, bytes)` saves a pasted or dropped image in the note's folder
and returns its path. It never replaces a file, picks a name no other file in the vault has,
refuses more than 25 MiB and refuses a read-only vault. The bytes are the raw request body;
the note path and name are URL-encoded headers.

`relationDefinition(name)` returns one relation's answers from `.notes-app/predicates.json`
with the file's hash (null when there is no file). `relationDefine(name, draft, expectedHash)`
writes them, and refuses a file that changed since it was read, a file it cannot read, answers
that would add a diagnostic, and a read-only vault. The saved file has its keys in alphabetical
order and keeps its line endings.

`typeDefine(draft)` writes `.notes-app/schemas/<id>.schema.json` for a new type and returns
that path. It never replaces a file or reuses an ID, and refuses a read-only vault.

## Stage 2 Host API — implemented (Codex, 2026-12-07)

Implemented from the consumer proposal. Rust commands, typed events, host client methods,
and generated bindings are available; the UI can now build on these APIs.

### Rules for every operation

- `base` and every `expected…` revision are the note's **file** revision from
  `noteRead`/`noteSave`, never an index revision.
- Before a block or schema write the UI saves dirty open notes and disables the action while
  a note is dirty or saving. A property edit on an open note goes through that note's editor
  session instead (`propertyPatchPreview`, below). The Host never patches under an open
  buffer; a stale revision is the safety net.
- A stale revision is a typed outcome (`conflict`), not an error, except where noted. Other
  refusals are `HostError` codes; the message is shown as written.
- Changed notes arrive through the usual `note_saved` / `file_changed` events; clean open
  buffers reload from those. There is no new event per operation.

### Blocks of a note

`noteBlocks(path)` → `NoteBlocks`:

```ts
type BlockRef = IndexedBlock["block"];                   // { note, block_id }: the handle every block operation takes
type IndexedBlock = {
  block: { note: string; block_id: string };             // block_id is opaque; pass it back unchanged
  kind: string;                  // heading paragraph list_item task list quote callout table code html rule math footnote
  line: number;
  authored_anchor: string | null;
  heading_path: string | null;
  can_make_portable: boolean;    // new
  can_move: boolean;             // new
};
type NoteBlocks = { revision: Revision; blocks: IndexedBlock[] };
```

`revision` is the *indexed* revision. The UI offers block actions only when it equals the
editor's base; otherwise it waits for `note_saved`.

The flags are computed by the core so the UI never copies its kind rules:

- `can_make_portable`: `blockMakePortable` can give the block an authored anchor (or it
  already has one). **False** for kinds `heading` (headings carry no anchors, D18), `list`
  (the container; its items are the blocks), `html`, `rule`, `math` and `footnote`, and for
  any block whose authored anchor is duplicated in the note. **True** for `paragraph`,
  `list_item`, `task`, `quote`, `callout`, `table` and `code`.
- `can_move`: the block can be the source of `blockMovePlan`. **False** for the same kinds
  and the same duplicate-anchor case. The two flags are equal today and kept separate so
  they can diverge. Neither flag says anything about revisions: a stale one still returns
  `conflict` or `stale_plan`.

### Write operations

| Need | Host API | Result |
| --- | --- | --- |
| Give a note one line ending | `noteNormalizeLineEndings(path, base)` | `SaveOutcome`. Only on request. Notes with mixed endings are editable without it, and no screen offers it yet. |
| Give a block a portable anchor | `blockMakePortable(path, base, blockId)` | `PortableEdit` |
| Review a block move | `blockMovePlan(source, destination, expectedSource, expectedDestination)` | `BlockMovePlanSummary`. Writes nothing. A new plan replaces the previous one. |
| Commit the reviewed move | `blockMoveCommit(moveId)` | `BlockMoveReport` |
| Review a block extraction (D80) | `blockExtractPlan(source, schemaId, title, expectedSource, carryOver)` | `BlockExtractPlanSummary` (destination, `embed_name`, referrers, `inherited` values, `carry_over` keys, `lost_promoted_edges`). Writes nothing. A new plan replaces the previous one. `schemaId` null makes a plain note named `title` in the source note's folder; a taken destination is refused with `already_exists`. `carryOver` lists inherited keys to write as file-level properties; an unknown key is refused. Status: `implemented`. |
| Commit the reviewed extraction | `blockExtractCommit(moveId)` | `BlockMoveReport`; follows the same journal, recovery and `block_move_updated` event as a move. `stale_plan` when the source, a listed referrer, or the indexed set of linking notes changed since the plan. Status: `implemented`. |
| Moves left unfinished | `blockMovesIncomplete()` | `IncompleteBlockMove[]` |
| Retry an unfinished move | `blockMoveResume(moveId)` | `BlockMoveReport` |
| Finish an unfinished move | `blockMoveFinish(moveId, confirmed)` | `BlockMoveFinish`: `finished` with a report, or `changed` listing notes that changed since the plan. `confirmed` names the changed revisions the person accepted. |
| Dismiss an unfinished move | `blockMoveDismiss(moveId)` | Drops the journal without writing any note. |

Refusal codes the UI handles: `block_gone`, `block_ambiguous`, `block_not_portable`,
`duplicate_anchor` (make portable and plan); `stale_plan` (a plan or commit whose revisions
no longer match: nothing is written, the UI says the notes changed and offers a fresh
plan); `unknown_plan` (commit with a plan the Host no longer holds); `unknown_move`
(resume, finish or dismiss of a move the Host has no journal for).

`blockMovePlan`, `blockMoveCommit` and `blockMoveResume` may take a moment while the Host
waits for earlier saves to be indexed; the UI shows them as busy.

All types below derive `Serialize` and `TS`; the TS is generated, never hand-written.
Internal bookkeeping (`written_hashes`, `sweep_written_hashes`) is `#[serde(skip)]` and
does not appear in the bindings.

```ts
// Result of blockMakePortable. Rust: enum PortableEdit, #[serde(tag = "outcome", rename_all = "snake_case")].
type PortableEdit =
  | { outcome: "saved"; revision: Revision;
      anchor: string;                    // the authored anchor the block now carries
      already_portable: boolean;         // true: nothing written, revision unchanged
      identity_warning: string | null }  // save succeeded; the catalog step failed (notice, not an error)
  | { outcome: "conflict"; disk: Revision };

// Rust: #[serde(tag = "kind", content = "target", rename_all = "snake_case")].
type BlockMovePosition =
  | { kind: "after"; target: BlockRef }          // after a block of the destination note
  | { kind: "end_of_note" }
  | { kind: "under_heading"; target: string };   // a heading_path of the destination note, e.g. "One#Sub"; the block goes at the end of that section, after its subsections. Unknown or ambiguous path: unsafe_patch
type BlockMoveDestination = { note: string; position: BlockMovePosition };

// Result of blockMovePlan.
type BlockMovePlanSummary = {
  move_id: string;                    // handle for blockMoveCommit
  source: BlockRef;
  destination: BlockMoveDestination;
  source_revision: Revision;
  destination_revision: Revision;
  anchor: string;                     // the anchor the block carries to the destination
  will_make_portable: boolean;        // true: the block had none; `anchor` is new and written at the destination
  referrers: { note: string; revision: Revision }[];  // notes whose links to the block will be rewritten
};

// Result of blockMoveCommit and blockMoveResume; payload of block_move_updated.
type BlockMoveReport = {
  move_id: string;
  state: "completed" | "incomplete";
  source: string;                     // note paths
  destination: string;
  anchor: string;
  source_revision: Revision | null;   // current revisions; null if the note cannot be read
  destination_revision: Revision | null;
  rewritten_notes: string[];          // notes this move changed
  skipped_referrers: { note: string; reason: string }[];  // left unchanged; reason shown as written
  pending_notes: string[];            // notes with a Markdown step still to do
  sweep_pending: boolean;             // a background check for further links to the block is not finished
  sweep_error: string | null;         // why that check stopped early; shown as written
  catalog_pending: boolean;           // the identity transition is not durable yet
  identity_error: string | null;      // why, when it failed
};

// Element of blockMovesIncomplete.
type IncompleteBlockMove = {
  move_id: string;
  source: string;
  destination: string;
  anchor: string;
  reason: string;                     // shown as written
  pending_notes: string[];
};
```

**`state`.** `completed` means every planned Markdown step finished: the block is in the
destination, gone from the source, and every planned referrer is rewritten (decision
2026-12-07, replacing the earlier "incomplete until the catalog step is durable"). Catalog
and sweep problems are warnings on a completed report, never a reason to call it
incomplete:

- `catalog_pending` true: the identity record in `.notes-app/` is not durable yet. The
  notes are final and the Host keeps retrying it, with backoff and again when the vault is
  next opened (or on `blockMoveResume`), so the person can do nothing about it and the UI
  shows **nothing** while it is pending. It shows a quiet warning only when pending has
  outlasted a retry: a `block_move_updated` report with `catalog_pending` true and
  `identity_error` set, or a move listed by `blockMovesIncomplete()` after a restart. The
  warning must stay visible (status bar, like *Not saved*) until a report arrives with
  `catalog_pending` false: if the record can never be written (for example `.notes-app/`
  is read-only), generated block IDs lose continuity across an index rebuild, so it is
  never dropped silently. The UI keeps no timer; the Host decides when a retry has failed.
- The sweep runs after the Markdown commit in every case, `incomplete` reports with skipped
  notes included, so `sweep_pending` is meaningful for both states.
  `sweep_pending` true and `sweep_error` null: the background check for links the plan did
  not list is still running; the dialog says so. `sweep_pending` false: it finished; notes
  it rewrote are in `rewritten_notes`, notes it could not rewrite are in
  `skipped_referrers`. `sweep_error` set: it stopped early; the dialog shows the message
  as a warning (some links may still point at the old note) and stops waiting.

`incomplete` means a Markdown step is unfinished and the person can act on it: a note
changed during the move (`pending_notes`, `skipped_referrers`). Until it finishes the
block may exist in both notes; the dialog says so and offers `blockMoveResume`.

**Event.** `{ type: "block_move_updated", report: BlockMoveReport }`, in the same
`VaultEvent` union as the others. The Host sends it when a report changes after the call
that returned it: a sweep finishes or fails, or a move replayed while the vault opens
changes state. The UI replaces the report it holds for that `move_id`. Notes a sweep or
replay rewrites also arrive as `note_saved` / `file_changed`. The UI calls
`blockMovesIncomplete()` after `opened` to list moves left over from last time (status bar,
like *Not saved*), whether a Markdown step or only the catalog record is outstanding, and
offers `blockMoveResume` on each; the result of a resume is its return value, and any
sweep it starts reports through the event.

### Schema

| Need | Host API | Result |
| --- | --- | --- |
| Versions and conflicts | `schemaStatus()` | `SchemaStatus[]`; event `schema_status_updated` |
| Adopt the active version | `schemaAdoptActive(schemaId, expectedActiveHash, expectedWorkingHash)` | `SchemaOutcome`. Atomic replace of the working file; no version event. |
| Keep the working file | `schemaKeepWorking(schemaId, expectedWorkingHash, competingHeads)` | `SchemaOutcome`. Works when the working content is one of the branches or an older version restored by hand. |

Adopt and keep refuse with HostError `duplicate_schema_id` for a schema with that
diagnostic; the UI hides both actions for it.

```ts
type SchemaState =
  | "in_sync"          // one head, and the working file is that version
  | "working_differs"  // one head, the working file is some other content (stale after sync, an unrecorded edit, an older version restored)
  | "conflict";        // more than one head: concurrent branches no version has resolved

type SchemaDiagnostic = {
  code: string;                       // in use: "duplicate_schema_id" (two files declare one $id). Unknown codes are shown by message.
  severity: "error" | "warning" | "info";
  message: string;                    // shown as written
};

type SchemaStatus = {
  schema_id: string;                  // the file's $id, else its file stem
  path: string;                       // vault-relative working file
  working_hash: string | null;        // BLAKE3 of the working file; null if it is missing
  active_hash: string | null;         // null until a version is recorded
  heads: string[];                    // content hashes of the current leaf versions
  state: SchemaState;
  diagnostics: SchemaDiagnostic[];
};

// Result of schemaAdoptActive and schemaKeepWorking. `stale`: an expected hash or the head set
// changed; nothing was written and `status` is the current one.
type SchemaOutcome =
  | { outcome: "done"; status: SchemaStatus }
  | { outcome: "stale"; status: SchemaStatus };

// Core-to-Host result of Catalog::resolve_schema_version; the Host maps resolved to
// `done` and stale_heads to `stale`. Rust: #[serde(tag = "outcome", rename_all = "snake_case")].
type SchemaResolution =
  | { outcome: "resolved"; hash: string }
  | { outcome: "stale_heads"; heads: string[] };

// Event, in the VaultEvent union: sent when the watcher sees a change in
// .notes-app/schemas or the catalog.
type SchemaStatusUpdated = { type: "schema_status_updated"; statuses: SchemaStatus[] };
```

Rust: `SchemaState` is an enum with `#[serde(rename_all = "snake_case")]`, `SchemaDiagnostic`
has a `severity` enum with the same attribute, and `SchemaStatus` and `SchemaOutcome`
(`#[serde(tag = "outcome", rename_all = "snake_case")]`) mirror the TS field for field.

## Stage 3 Host API — implemented

The renderer can query indexed notes or blocks with typed filters. It sends schema formula
IDs, never formula text or SQL. The core reads formulas from the matched note schema and
returns values with per-cell diagnostics. Formula errors produce `null` for that cell and
do not fail the page.

The Host surface is implemented in Rust and uses typed query requests. Formulas are
bounded and return per-cell diagnostics. Saved views are loaded from `.notes-app/views/`,
run through the index query path, and write back only through the revision-checked
property patcher. D27's proposed second inheritance axis remains deferred.

```ts
type QueryRequest = {
  scope: "notes" | "blocks";
  filters: QueryFilter[];
  formula_ids: string[];             // schema field keys
  cursor: string | null;             // last row's entity_id from the previous page
  page_size: number;                 // 1..=1000
  today: string;                     // local date, YYYY-MM-DD, used by today()
};

type QueryFilter = {
  property: string;
  operator: "equal" | "not_equal" | "less" | "less_equal" | "greater" |
            "greater_equal" | "contains" | "is_null" | "is_not_null";
  value: unknown | null;             // null only for is_null/is_not_null
};

type QueryRow = {
  entity_id: string;                 // note path for notes; block ID for blocks
  note: string;
  block_id: string | null;
  kind: string | null;
  properties: EffectiveProperty[];
  formulas: Record<string, FormulaResult>;
};

type FormulaResult = {
  value: FormulaValue;               // tagged union: null, bool, number, text, date
  diagnostics: FormulaDiagnostic[];  // severity: info | warning
};

type QuerySubscription = {
  subscription_id: string;
  initial: QueryPage;
};

type QueryDelta = {
  subscription_id: string;
  added: QueryRow[];
  changed: QueryRow[];
  removed: string[];                 // entity IDs
};
```

| Name | Input | Output | Errors | Guarantee |
| --- | --- | --- | --- | --- |
| Query one page | `QueryRequest` | `QueryPage` | `invalid_query` for malformed limits or filters | Typed filters and formula IDs only; formula diagnostics stay with each cell. |
| Subscribe to a query | `QueryRequest` | `QuerySubscription`; later `query_updated` events | `invalid_query` for malformed limits or filters | Registration and initial results share one publication point. |
| Stop query updates | subscription ID | `boolean` | None | Returns false when already removed. |
| Rank link suggestions | current note, field, text, limit | `LinkSuggestion[]` | Missing current note returns `not_a_note` | `disambiguate_by` only changes completion ranking; existing links resolve unchanged. |
| Suggest property link targets | current note, field, text, limit | `LinkSuggestion[]` | Missing current note returns `not_a_note` | Applies the field's predicate range before the ordinary `[[` completion ranking and limit. |
| List saved views | None | `SavedViewRegistry` with valid specs and file diagnostics | Unreadable directory returns a diagnostic | Invalid specs never stop the vault from opening. |
| Read a saved view | ID | `SavedViewDocument { view, hash }` | Missing or invalid ID returns `invalid_query` | Hash identifies the exact bytes used for an update check. |
| Validate a saved view | `SavedViewSpec` | `SavedViewValidation` | Validation errors are returned in the result | Validation writes nothing. |
| Save a saved view | `SavedViewSaveRequest` | `SavedViewDocument` | `stale_plan` on create/update hash conflict | Creates without replacement or atomically replaces only the revision the caller read. |
| Run a saved view | `SavedViewRequest` | `SavedViewResult` with a page, groups, and declared relation edges | Invalid view, stale cursor, or bad page size returns `invalid_query` | Expressions compile in Rust; SQL is never accepted from the renderer. |
| Apply a view write-back | `SavedViewWriteBack` | `SaveOutcome` | Stale note revision returns `conflict`; undeclared action returns `invalid_query` | Drop and connect edits use the revision-checked property patcher. |

Filters use effective properties for blocks (including inherited values) and note properties
for notes. Missing values only match `is_null`; ordinary comparisons keep rows only when
the comparison is true. `contains` checks string substrings or list elements. Formula
diagnostics stay attached to their result cell; empty task progress is `null` with an info
diagnostic. The supported formulas include property references, arithmetic and comparisons,
`if`, `coalesce`, `min`, `max`, `today()`, `days_between`, task rollups, backlink counts,
relation in-degree, declared-predicate closure collections, and bounded collection filters.
The `relational_children` mapping remains an audit question because the roadmap defines it
using a predicate name while D25 forbids naming that predicate in core code.

Declared inverse and symmetric predicates project virtual relation properties using
their configured names. Their origin is `virtual`; no Markdown is rewritten to store
reciprocal links.

`querySubscribe` returns the initial page and registers that exact page for deltas. A row is
added or removed when it enters or leaves the filtered page; a changed row includes updated
properties or formula results. Deltas are sent only after the index and vault snapshot have
published together. Subscriptions belong to one open vault session and are discarded when
that session closes. The Host supplies its local date for each request; callers should
refresh a subscription at local midnight if a displayed formula uses `today()`.
Malformed limits or filter/value combinations return HostError `invalid_query`.

Rust exports `QueryRequest`, `QueryFilter`, `QueryPage`, `QueryRow`, `QuerySubscription`,
`QueryDelta`, `FormulaValue`, `FormulaResult`, `FormulaDiagnostic`, and `FormulaSeverity` to
the generated bindings. No raw SQL or formula source crosses the Host API.

## Stage 2 source-edit Host API — implemented

| Name | Input | Output | Errors | Guarantee |
| --- | --- | --- | --- | --- |
| `noteSaveEdits` | Vault-relative note path, sequential `SourceEdit` batches, base revision | `SaveOutcome` | Stale revision returns `conflict`; invalid UTF-8 or source boundaries return `unsafe_patch` | Saves only when the disk still has the base revision; every batch is mapped from a fresh immutable map and untouched bytes are preserved. |
| `noteApplyEdits` | Exact source text and sequential `SourceEdit` batches | Exact updated source text | Invalid UTF-8 or source boundaries return `unsafe_patch` | Applies the same revision-by-revision mapping without writing a vault file, for draft recovery and explicit overwrite. |

## Stage 2 property inspector Host API — implemented

| Name | Input | Output | Errors | Guarantee |
| --- | --- | --- | --- | --- |
| `propertyInspector` | Note path, optional cursor line, optional file/block scope, local date | Revision, selected scope, breadcrumb, schema fields, effective and derived properties, diagnostics | Missing note or a block outside the note returns a typed host error | The revision and indexed property rows describe the same published index snapshot. |
| `propertyPatch` | Note path, base revision, file/block scope, declared field key, add/set/remove patch | `SaveOutcome` | Stale revision returns `conflict`; duplicate values or unsafe spans return `unsafe_patch` | Edits only the requested scope through a revision-checked patch; schema diagnostics never reject the save. |
| `propertyPromote` | Note path, base revision, scope, field key, expected app-property heads | `SaveOutcome` | Stale note or catalog heads return conflict; a missing app value returns a catalog error | Markdown is saved before the app value is retired; if retirement fails, the copied Markdown value remains and the catalog value is retained for recovery. |
| `propertyDemote` | Note path, base revision, scope, field key, expected app-property heads | `SaveOutcome` | Stale note or catalog heads return conflict; duplicate or missing Markdown values return `unsafe_patch` | The app value is recorded before Markdown is removed; if the Markdown patch fails, the app value remains available for recovery. |

## Stage 4 open-session inspector Host API — implemented

| Name | Input | Output | Errors | Guarantee |
| --- | --- | --- | --- | --- |
| `propertyPatchPreview` | Note path, base revision, LF-normalized open draft, file/block scope, declared field key, add/set/remove patch | `SourceEdit[]`, or `null` when the disk revision is stale | Missing note, invalid encoding, duplicate values, or unsafe spans return a typed host error | Rust prepares the property edit against the current draft without writing. The editor applies it to the canonical session, whose normal revision-checked save path preserves source bytes and records shared undo history. |

## W5 context slice Host API — implemented

| Name | Input | Output | Errors | Guarantee |
| --- | --- | --- | --- | --- |
| `contextCompile` (`context.compile`) | `ContextRequest { context_id, note_path }` | `ContextPacket { context_id, format, text }` | `context_limit_too_small` when `max_chars` cannot hold the start note's header and the left-out marker; `invalid_query` for an unknown ID or an invalid spec; `not_a_note` for a missing start note | The same core call as `notes context`, on one published index snapshot: read-only, and the same bytes for the same vault (D127). |

The roadmap's contract row names the start note `note_id`; like `note.patch`, the Host
takes it as a vault-relative path. No screen calls `contextCompile` yet: the roadmap
specifies the request but no UI for it. Until one does, the client is `contextApi` in
`app/src/host/api/context.ts`, not a method on `host`, so it stays out of the entry bundle.

## Migrations Host API (5.8) — implemented

| Name | Input | Output | Errors | Guarantee |
| --- | --- | --- | --- | --- |
| `migrationsList` | None | `MigrationSummary[]` by ID: description, whether applied, and any problem | An unreadable folder or catalog returns a typed host error | Reads only. One invalid spec is listed with its problem and never hides the others. |
| `migrationPlan` | Migration ID | `MigrationReport` with status `planned` or `already_applied` | Unknown ID or invalid spec returns a typed host error | The dry run: files, exact byte-span patches, app-value changes and skipped files. Nothing is written. |
| `migrationApply` | The reviewed `MigrationReport`, vault generation | `MigrationReport` with status `applied`, `partial` or `already_applied` | `stale_plan` when a fresh plan differs from the reviewed one; `read_only`; `vault_changed` | Writes only the plan the person accepted, through the same journaled, revision-checked run as `notes migrate --apply`. A file with an unsaved draft is skipped and listed. The run records `migration.apply` once (D35). |

The client is `migrationsApi` in `app/src/host/api/migrations.ts`, used only by the
migration sheet, which loads on demand. The command palette's `migration.run` opens a sheet that lists the migrations, shows the
plan, and applies it only on "Apply this plan". Migrations walk the folder as it is on
disk, as the CLI does, so a plan never comes from an index that trails an external edit.

### Later round

The consumer's rules: `base` is a file
revision. Markdown property controls on an open note use its current session draft; catalog
value edits and cross-store promote/demote still need a defined undo transaction rule.
