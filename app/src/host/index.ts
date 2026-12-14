// The Host API client: the only module that talks to Tauri. Every screen goes through
// `host`, so the renderer behind it can be swapped without touching the screens.

import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ask, message, open } from "@tauri-apps/plugin-dialog";
import type { AppPropertyRestore, AppPropertyState, AppPropertyWrite, Backlink, BackupOptions, BackupReport, BlockMoveDestination, BlockMoveFinish, BlockMovePlanSummary, BlockMoveReport, BlockRef, CatalogDeviceState, DraftRestoreOutcome, CatalogSyncState, CloseRequest, Diagnostic, EffectiveProperty, EmbedLoad, Hit, HostError, IdentityReview, ImportReport, IncompleteBlockMove, LinkSuggestion, LinkTarget, LiveParse, Metrics, NoteAnchors, NoteBlocks, NoteIdentityReview, NoteSource, OpenedVault, NoteState, PortableEdit, PropertyInspector, PropertyKey, PropertyMoveOutcome, PropertyMoveRequest, PropertyPatch, PropertyTarget, QueryPage, QueryRequest, QuerySubscription, RenameReport, Rendered, Revision, RuleFailureSummary, SaveOutcome, SchemaOutcome, SchemaStatus, SourceEdit, TagCount, TreeEntry, VaultEnvelope, VaultEvent, VaultInfo, VaultSnapshot, WorkspaceConflict, WorkspaceProblem } from "./types";
import type { LayoutPanelViewRequest, LayoutPanelViewSaveRequest, SavedViewDocument, SavedViewRegistry, SavedViewRequest, SavedViewResult, SavedViewSort, SavedViewWriteBack, SavedViewWriteBackOutcome } from "./types";
import type { LayoutRegistry, LayoutSaveRequest, LayoutSaveTextRequest, LayoutDocument } from "./types";
import type { KeymapFile } from "./types";
import type { ViewBlockResult } from "./types";
import type { ConstructorSelection } from "./types";
import type { ExtensionCommandRun, ExtensionImportNote, ExtensionInfo, ExtensionPatch, ExtensionPatchOutcome } from "./types";
import type { ThemeLoad } from "./types";

export type * from "./types";

export type ViewBlockTargetInput =
  | { kind: "live"; note_id: string; rev: number; block_ordinal: number };
export type ViewBlockRunInput = {
  path: string;
  target: ViewBlockTargetInput;
  sort: SavedViewSort[] | null;
  cursor: string | null;
  page_size: number;
};
export type ViewBlockSaveInput = {
  path: string;
  target: ViewBlockTargetInput;
  sort: SavedViewSort[] | null;
};

const CLOSE_FLUSH_TIMEOUT_MS = 15_000;
const CLOSE_REQUESTED_EVENT = "host://close-requested";

// Retain the channel for the lifetime of the renderer while Rust holds its callback.
let eventChannel: Channel<VaultEnvelope> | undefined;

/** The generation of the vault the screens show. Each `vault_open` makes a higher one;
 *  events and read results from an older one are dropped. */
let generation = 0;

function adopt(g: number) {
  if (g > generation) generation = g;
}

const vaultChanged = (): HostError => ({ code: "vault_changed", message: "Another folder was opened meanwhile." });

function localToday(): string {
  const date = new Date();
  const year = date.getFullYear().toString().padStart(4, "0");
  const month = (date.getMonth() + 1).toString().padStart(2, "0");
  const day = date.getDate().toString().padStart(2, "0");
  return `${year}-${month}-${day}`;
}

/** A read of the open vault. If another folder opens before the answer arrives, the
 *  answer is about the old vault and is refused with `vault_changed`. Writes are not
 *  wrapped: they go to the vault they were sent to, and their outcome is still true. */
async function read<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const asked = generation;
  const result = await invoke<T>(command, args);
  if (generation !== asked) throw vaultChanged();
  return result;
}

export const host = {
  async pickFolder(title = "Open folder"): Promise<string | null> {
    const picked = await open({ directory: true, multiple: false, title });
    return typeof picked === "string" ? picked : null;
  },
  /** A native yes/no question; true only when the person says yes. */
  askYesNo: (message: string, title: string) => ask(message, { title, kind: "warning" }),
  /** Asks whether a folder carrying a known vault ID is a copy or the same vault moved
   *  (D67). Null when the person cancels. */
  async askCopyOrMove(text: string): Promise<"copy" | "move" | null> {
    const copy = "It is a copy";
    const moved = "It moved here";
    const answer = await message(text, {
      title: "Same vault in two places",
      kind: "warning",
      buttons: { yes: copy, no: moved, cancel: "Cancel" },
    });
    if (answer === copy || answer === "Yes") return "copy";
    if (answer === moved || answer === "No") return "move";
    return null;
  },
  /** Remembers a local folder for this device's index and drafts (D66). */
  /** Remembers a local folder for this device's stores; refused inside `vault` (D66). */
  /** Rescans the open vault's files; Refresh in a read-only vault (D69). */
  vaultRefresh: () => invoke<void>("vault_refresh"),
  /** Explicitly backs up a bad vault.json and assigns a new ID (D77). */
  vaultIdentityRecreate: () => invoke<string | null>("vault_identity_recreate", { generation }),
  indexLocationSet: (path: string, vault?: string) =>
    invoke<void>("index_location_set", { path, vault: vault ?? null }),
  /** Opens a vault. `readOnly` opens it with an in-memory index and nothing written, for
   *  when no local folder can hold its stores (D66). */
  async vaultOpen(
    path: string,
    options: { duplicate?: "copy" | "move"; readOnly?: boolean } = {},
  ): Promise<{ info: VaultInfo; vaultKey: string; readOnly: boolean }> {
    const opened = await invoke<OpenedVault>("vault_open", {
      path,
      duplicate: options.duplicate ?? null,
      readOnly: options.readOnly ?? false,
    });
    adopt(opened.generation);
    return { info: opened.info, vaultKey: opened.vault_key, readOnly: opened.read_only };
  },
  /** Tree, totals and diagnostics, read together from one vault session. */
  vaultSnapshot: () => read<VaultSnapshot>("vault_snapshot"),
  treeList: () => read<TreeEntry[]>("tree_list"),
  async pickFile(title: string, extensions: string[]): Promise<string | null> {
    const picked = await open({ multiple: false, title, filters: [{ name: title, extensions }] });
    return typeof picked === "string" ? picked : null;
  },
  vaultInfo: () => read<VaultInfo>("vault_info"),
  diagnostics: () => read<Diagnostic[]>("vault_diagnostics"),
  workspaceProblems: () => read<WorkspaceProblem[]>("workspace_problems", { today: localToday() }),
  workspaceConflicts: () => read<WorkspaceConflict[]>("workspace_conflicts"),
  noteIdentityReviews: () => read<NoteIdentityReview[]>("note_identity_reviews"),
  noteIdentityId: (path: string) => read<string | null>("note_identity_id", { path }),
  noteSchemaIds: (path: string) => read<string[]>("note_schema_ids", { path }),
  noteIdentityPath: (noteId: string) => read<string | null>("note_identity_path", { noteId }),
  blockIdentityPath: (blockId: string) => read<string | null>("block_identity_path", { blockId }),
  noteIdentityRelink: (fromPath: string, toPath: string) =>
    invoke<string>("note_identity_relink", { fromPath, toPath }),
  noteIdentityDismiss: (noteId: string, candidatePaths: string[]) =>
    invoke<void>("note_identity_dismiss", { noteId, candidatePaths }),
  noteRender: (path: string) => read<Rendered>("note_render", { path }),
  noteRead: (path: string) => read<NoteSource>("note_read", { path }),
  noteCheck: (path: string, base: Revision) => read<NoteState>("note_check", { path, base }),
  /** An embed's target and, for a note, its rendering, from one vault session. */
  embedLoad: (target: string, currentPath: string) => read<EmbedLoad | null>("embed_load", { target, currentPath }),
  noteSave: (path: string, text: string, base: Revision) =>
    invoke<SaveOutcome>("note_save", { path, text, base }),
  noteSaveEdits: (path: string, batches: SourceEdit[][], base: Revision) =>
    invoke<SaveOutcome>("note_save_edits", { path, batches, base }),
  noteApplyEdits: (source: string, batches: SourceEdit[][]) =>
    invoke<string>("note_apply_edits", { source, batches }),
  /** Opens or restarts an editor session's live parse (7.2); `source` when it is not the
   *  file on disk (a restored draft). */
  liveOpen: (key: string, path: string, revision: number, source?: string) =>
    read<LiveParse>("live_open", { key, path, revision, source: source ?? null }),
  /** Feeds coalesced edit batches; answers the reparsed blocks tagged with `revision`. */
  liveEdit: (key: string, revision: number, batches: SourceEdit[][]) =>
    read<LiveParse>("live_edit", { key, revision, batches }),
  /** Resolves a canonical block against the exact text in its live session. */
  liveBlockOrdinal: (key: string, path: string, blockId: string) =>
    read<[number, number | null]>("live_block_ordinal", { key, path, blockId }),
  liveClose: (key: string) => invoke<void>("live_close", { key }),
  /** Runs a fenced `view` block by its core-parsed ordinal and live revision. */
  viewBlockRun: (request: ViewBlockRunInput) => read<ViewBlockResult>(
    "view_block_run",
    { request: { ...request, today: localToday() } },
  ),
  /** Save as view on an inline view block: a new view file with a generated ID (D99). */
  viewBlockSave: (request: ViewBlockSaveInput) => invoke<SavedViewDocument>(
    "view_block_save",
    { request: { ...request, today: localToday() } },
  ),
  effectiveProperties: (blockId: string) => read<EffectiveProperty[]>("property_effective", { blockId, today: localToday() }),
  propertyInspector: (path: string, line?: number, target?: PropertyTarget) =>
    read<PropertyInspector>("property_inspector", { path, line: line ?? null, target: target ?? null, today: localToday() }),
  ruleFailureSummaries: () => read<RuleFailureSummary[]>("rule_failure_summaries", { today: localToday() }),
  /** Typed property filters and schema formula IDs. The local date supplies today(). */
  typedQuery: (request: Omit<QueryRequest, "today">) => read<QueryPage>("typed_query", {
    request: { ...request, today: localToday() },
  }),
  /** Starts live updates delivered as `query_updated` VaultEvents. */
  querySubscribe: (request: Omit<QueryRequest, "today">) => invoke<QuerySubscription>("query_subscribe", {
    request: { ...request, today: localToday() },
  }),
  queryUnsubscribe: (subscriptionId: string) => invoke<boolean>("query_unsubscribe", {
    subscriptionId,
  }),
  workspaceStateRead: () => read<import("./types").WorkspaceState>("workspace_state_read"),
  /** One zoom step; the host applies it and keeps it in workspace state (D31). */
  windowZoom: (change: import("./types").ZoomChange) => invoke<number>("window_zoom", { change }),
  workspaceStateWrite: (vaultKey: string, value: import("./types").WorkspaceState) =>
    invoke<import("./types").WorkspaceState>("workspace_state_write", { vaultKey, generation, value }),
  themeActive: () => read<ThemeLoad>("theme_active"),
  /** The serialized free-form stylesheet when this device's switch is on (D156). */
  freeFormCssLoad: () => read<import("./types").FreeFormCssLoad>("free_form_css_load"),
  freeFormCssSetEnabled: (enabled: boolean) =>
    invoke<import("./types").FreeFormCssLoad>("free_form_css_set_enabled", { enabled, generation }),
  layoutsList: () => read<LayoutRegistry>("layouts_list"),
  keymapRead: () => read<KeymapFile>("keymap_read"),
  layoutSave: (request: LayoutSaveRequest) =>
    invoke<LayoutDocument>("layout_save", { request, generation }),
  layoutSaveText: (request: LayoutSaveTextRequest) =>
    invoke<LayoutDocument>("layout_save_text", { request, generation }),
  savedViewsList: () => read<SavedViewRegistry>("saved_views_list"),
  savedViewRead: (id: string) => read<SavedViewDocument>("saved_view_read", { id }),
  savedViewRun: (request: Omit<SavedViewRequest, "today">) => read<SavedViewResult>(
    "saved_view_run",
    { request: { ...request, today: localToday() } },
  ),
  layoutPanelViewRun: (request: Omit<LayoutPanelViewRequest, "today">) => read<SavedViewResult>(
    "layout_panel_view_run",
    { request: { ...request, today: localToday() } },
  ),
  layoutPanelViewSave: (request: LayoutPanelViewSaveRequest) => invoke<SavedViewDocument>(
    "layout_panel_view_save",
    { request },
  ),
  savedViewWriteBack: (request: SavedViewWriteBack) =>
    invoke<SavedViewWriteBackOutcome>("saved_view_write_back", { request }),
  appProperty: (entity: string, key: string) => read<AppPropertyState>("property_app", { entity, key }),
  setAppProperty: (entity: string, key: string, value: unknown, expectedHeads: string[]) =>
    invoke<AppPropertyState>("property_app_set", { entity, key, value, expectedHeads }),
  setAppProperties: (entity: string, writes: AppPropertyWrite[]) =>
    invoke<AppPropertyState[]>("property_app_set_batch", { entity, writes }),
  /** Undo or redo of app-only values on an open note (D98): head-checked as one batch. */
  restoreAppProperties: (entity: string, restores: AppPropertyRestore[]) =>
    invoke<AppPropertyState[]>("property_app_restore", { entity, restores }),
  resolveAppProperty: (entity: string, key: string, present: boolean, value: unknown, competingHeads: string[]) =>
    invoke<AppPropertyState>("property_app_resolve", { entity, key, present, value, competingHeads }),
  propertyPatch: (path: string, base: Revision, target: PropertyTarget, key: string, patch: PropertyPatch) =>
    invoke<SaveOutcome>("property_patch", { path, base, target, key, patch }),
  /** Prepares a Markdown property change against an open session's current document. A
   *  null result means the disk no longer has the inspector's base revision. */
  propertyPatchPreview: (path: string, base: Revision, source: string, target: PropertyTarget, key: string, patch: PropertyPatch) =>
    invoke<SourceEdit[] | null>("property_patch_preview", { path, base, source, target, key, patch }),
  propertyPromote: (path: string, base: Revision, target: PropertyTarget, key: string, expectedHeads: string[]) =>
    invoke<SaveOutcome>("property_promote", { path, base, target, key, expectedHeads }),
  propertyDemote: (path: string, base: Revision, target: PropertyTarget, key: string, expectedHeads: string[]) =>
    invoke<SaveOutcome>("property_demote", { path, base, target, key, expectedHeads }),
  propertyMove: (request: PropertyMoveRequest) =>
    invoke<PropertyMoveOutcome>("property_move", { request }),
  taskToggle: (path: string, base: Revision, blockId: string) =>
    invoke<SaveOutcome>("task_toggle", { path, base, blockId }),
  blockIdentityReviews: () => read<IdentityReview[]>("block_identity_reviews"),
  blockIdentityRelink: (blockId: string, candidateId: string) =>
    invoke<string>("block_identity_relink", { blockId, candidateId }),
  blockIdentityDismiss: (blockId: string, candidateIds: string[]) =>
    invoke<void>("block_identity_dismiss_review", { blockId, candidateIds }),
  catalogSyncStatus: () => read<CatalogSyncState>("catalog_sync_status"),
  catalogDevices: () => read<CatalogDeviceState[]>("catalog_devices"),
  catalogDeviceRetire: (deviceId: string, confirmed: boolean) =>
    invoke<CatalogDeviceState[]>("catalog_device_retire", { deviceId, confirmed }),
  draftPut: (path: string, text: string) => invoke<void>("draft_put", { path, text }),
  draftList: () => invoke<string[]>("draft_list"),
  draftRead: (path: string) => invoke<string | null>("draft_read", { path }),
  draftDelete: (path: string) => invoke<void>("draft_delete", { path }),
  /**
   * Registers the UI's bounded save flush for native window-close and app-quit requests.
   * A thrown handler or one that takes more than 15 seconds cancels that close request.
   */
  async onCloseRequested(handler: () => Promise<void>): Promise<() => void> {
    let work: Promise<boolean> | null = null;
    const flush = (): Promise<boolean> => {
      if (!work) {
        const current = Promise.resolve()
          .then(handler)
          .then(() => true, (error: unknown) => {
            console.error("Close was canceled because editor saves did not finish:", error);
            return false;
          });
        work = current.finally(() => { work = null; });
      }

      const current = work!;
      let timer: ReturnType<typeof setTimeout> | undefined;
      const timeout = new Promise<boolean>((resolve) => {
        timer = setTimeout(() => resolve(false), CLOSE_FLUSH_TIMEOUT_MS);
      });
      return Promise.race([current, timeout]).finally(() => {
        if (timer !== undefined) clearTimeout(timer);
      });
    };

    const unlisten = await listen<CloseRequest>(CLOSE_REQUESTED_EVENT, async ({ payload }) => {
      const allow = await flush();
      try {
        await invoke<void>("close_request_complete", { requestId: payload.requestId, allow });
      } catch (error) {
        console.error("Could not finish the close request:", error);
      }
    });

    try {
      await invoke<void>("close_handler_ready", { ready: true });
    } catch (error) {
      unlisten();
      throw error;
    }

    let disposed = false;
    return () => {
      if (disposed) return;
      disposed = true;
      unlisten();
      void invoke<void>("close_handler_ready", { ready: false }).catch((error: unknown) => {
        console.error("Could not unregister the close handler:", error);
      });
    };
  },
  search: (query: string, limit = 200) => read<Hit[]>("search", { query, limit }),
  linkResolve: (target: string) => read<LinkTarget | null>("link_resolve", { target }),
  linkBacklinks: (path: string) => read<Backlink[]>("link_backlinks", { path }),
  assetUrl: (path: string) => read<string>("asset_url", { path }),
  /** Creates a note (".md" is added if missing); never replaces a file. Returns its path. */
  noteCreate: (path: string, text = "") => invoke<string>("note_create", { path, text }),
  vaultImport: (source: string, destination: string) =>
    invoke<ImportReport>("vault_import", { source, destination }),
  vaultExportObsidian: (destination: string) =>
    invoke<ImportReport>("vault_export_obsidian", { destination }),
  vaultBackupWorkspace: (destination: string, options: BackupOptions) =>
    invoke<BackupReport>("vault_backup_workspace", { destination, options }),
  /** Restores unsaved drafts from a backup of this vault; without `confirmed` it only counts them. */
  vaultRestoreDrafts: (backup: string, confirmed: boolean) =>
    invoke<DraftRestoreOutcome>("vault_restore_drafts", { backup, confirmed }),
  folderCreate: (path: string) => invoke<void>("folder_create", { path }),
  /** Renames or moves a note, attachment or folder and rewrites the links to it. */
  pathRename: (from: string, to: string) => invoke<RenameReport>("path_rename", { from, to }),
  /** Undoes the last rename, restoring links in notes not edited since. */
  renameUndo: () => invoke<RenameReport>("rename_undo"),
  /** Moves to the vault's .trash folder. Returns the new path. */
  pathTrash: (path: string) => invoke<string>("path_trash", { path }),
  /** Notes to offer while typing `[[query`, by name or alias. */
  linkSuggest: (query: string, limit = 50) => read<LinkSuggestion[]>("link_suggest", { query, limit }),
  linkSuggestForNote: (currentNote: string, field: string, query: string, limit = 50) =>
    read<LinkSuggestion[]>("link_suggest_for_note", { currentNote, field, query, limit }),
  linkSuggestForProperty: (currentNote: string, field: string, query: string, limit = 50) =>
    read<LinkSuggestion[]>("link_suggest_for_property", { currentNote, field, query, limit }),
  /** Headings and block IDs of one note, for `[[Note#` and `[[Note#^`. */
  noteAnchors: (path: string) => read<NoteAnchors>("note_anchors", { path }),
  noteBlocks: (path: string) => read<NoteBlocks>("note_blocks", { path }),
  noteNormalizeLineEndings: (path: string, base: Revision) =>
    invoke<SaveOutcome>("note_normalize_line_endings", { path, base }),
  blockMakePortable: (path: string, base: Revision, blockId: string) =>
    invoke<PortableEdit>("block_make_portable", { path, base, blockId }),
  blockMovePlan: (
    source: BlockRef,
    destination: BlockMoveDestination,
    expectedSource: Revision,
    expectedDestination: Revision,
  ) => read<BlockMovePlanSummary>("block_move_plan", {
    source,
    destination,
    expectedSource,
    expectedDestination,
  }),
  blockMoveCommit: (moveId: string) => invoke<BlockMoveReport>("block_move_commit", { moveId }),
  blockMovesIncomplete: () => read<IncompleteBlockMove[]>("block_moves_incomplete"),
  blockMoveResume: (moveId: string) => invoke<BlockMoveReport>("block_move_resume", { moveId }),
  /** `confirmed` maps each changed note the person accepted to the hash it was shown with. */
  blockMoveFinish: (moveId: string, confirmed: Record<string, string>) =>
    invoke<BlockMoveFinish>("block_move_finish", { moveId, confirmed }),
  blockMoveDismiss: (moveId: string) => invoke<void>("block_move_dismiss", { moveId }),
  schemaStatus: () => read<SchemaStatus[]>("schema_status"),
  extensionsList: () => read<ExtensionInfo[]>("extensions_list"),
  extensionSetEnabled: (id: string, enabled: boolean) =>
    invoke<void>("extension_set_enabled", { id, enabled, generation }),
  extensionRunCommand: (id: string, entrypoint: string, note: string | null) =>
    invoke<ExtensionCommandRun>("extension_run_command", { id, entrypoint, note, today: localToday(), generation }),
  extensionApplyPatches: (patches: ExtensionPatch[]) =>
    invoke<ExtensionPatchOutcome[]>("extension_apply_patches", { patches, generation }),
  extensionImportPlan: (id: string, entrypoint: string, file: string) =>
    invoke<ExtensionImportNote[]>("extension_import_plan", { id, entrypoint, file, today: localToday(), generation }),
  extensionImportApply: (notes: ExtensionImportNote[]) =>
    invoke<string[]>("extension_import_apply", { notes, generation }),
  extensionExport: (id: string, entrypoint: string, note: string, folder: string) =>
    invoke<string[]>("extension_export", { id, entrypoint, note, folder, today: localToday(), generation }),
  constructorSelection: (schemaHints: string[]) => read<ConstructorSelection>(
    "constructor_selection",
    { schemaHints },
  ),
  constructorSchemaHints: (sourcePath: string, editorPosition: number) => read<string[]>(
    "constructor_schema_hints",
    { sourcePath, editorPosition },
  ),
  constructorCreate: (schemaId: string, title: string) => invoke<string>(
    "constructor_create",
    { schemaId, title },
  ),
  schemaAdoptActive: (
    schemaId: string,
    expectedActiveHash: string | null,
    expectedWorkingHash: string | null,
  ) => invoke<SchemaOutcome>("schema_adopt_active", {
    schemaId,
    expectedActiveHash,
    expectedWorkingHash,
  }),
  schemaKeepWorking: (
    schemaId: string,
    expectedWorkingHash: string | null,
    competingHeads: string[],
  ) => invoke<SchemaOutcome>("schema_keep_working", {
    schemaId,
    expectedWorkingHash,
    competingHeads,
  }),
  /** Note HTML made safe for `innerHTML` by the Rust sanitiser; keeps styling. One answer per fragment. */
  htmlSanitize: (fragments: string[]) => invoke<string[]>("html_sanitize", { fragments }),
  /** Indexed tags and their note counts. */
  tagList: () => read<TagCount[]>("tag_list"),
  /** Notes with the tag or a tag nested under it. */
  tagNotes: (tag: string) => read<string[]>("tag_notes", { tag }),
  /** Notes whose front matter has `key` (equal to, or for a list containing, `value`). */
  propertyNotes: (key: string, value?: string) => read<string[]>("property_notes", { key, value: value ?? null }),
  propertyKeys: () => read<PropertyKey[]>("property_keys"),
  propertyValues: (key: string, limit = 100) => read<string[]>("property_values", { key, limit }),
  /** Vault events, only from the vault the screens show (see `generation`). */
  subscribe(onEvent: (e: VaultEvent) => void): Promise<void> {
    eventChannel = new Channel<VaultEnvelope>();
    eventChannel.onmessage = (envelope) => {
      if (envelope.generation < generation) return;
      adopt(envelope.generation);
      onEvent(envelope.event);
    };
    return invoke<void>("vault_subscribe", { onEvent: eventChannel });
  },
  uiReady: () => invoke<number>("ui_ready"),
  metrics: () => invoke<Metrics>("metrics"),
};

/** Words for any error the host returns, or anything else thrown. */
export function errorText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as HostError).message);
  return String(e);
}
