// Typed queries, workspace state, saved views, layouts, the keymap and the theme.

import { invoke } from "@tauri-apps/api/core";
import { read, generation, localToday } from "../transport";
import type { CanvasEditRequest, CanvasMoveRequest, KeymapFile, LayoutDocument, LayoutPanelViewRequest, LayoutPanelViewSaveRequest, LayoutRegistry, LayoutSaveRequest, LayoutSaveTextRequest, QueryPage, QueryRequest, QuerySubscription, SavedViewDocument, SavedViewRegistry, SavedViewRequest, SavedViewResult, SavedViewWriteBack, SavedViewWriteBackOutcome } from "../types";

export const viewsApi = {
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
  workspaceStateRead: () => read<import("../types").WorkspaceState>("workspace_state_read"),
  workspaceStateWrite: (vaultKey: string, value: import("../types").WorkspaceState) =>
    invoke<import("../types").WorkspaceState>("workspace_state_write", { vaultKey, generation, value }),
  layoutsList: () => read<LayoutRegistry>("layouts_list"),
  keymapRead: () => read<KeymapFile>("keymap_read"),
  layoutSave: (request: LayoutSaveRequest) =>
    invoke<LayoutDocument>("layout_save", { request, generation }),
  layoutSaveText: (request: LayoutSaveTextRequest) =>
    invoke<LayoutDocument>("layout_save_text", { request, generation }),
  savedViewsList: () => read<SavedViewRegistry>("saved_views_list"),
  savedViewRead: (id: string) => read<SavedViewDocument>("saved_view_read", { id }),
  /** Moves canvas cards; only coordinates change, and a stale hash conflicts (W6). */
  canvasCardsMove: (request: CanvasMoveRequest) => invoke<SavedViewDocument>("canvas_cards_move", { request }),
  /** Adds and removes canvas cards; the core picks IDs and note identities (W6). */
  canvasCardsEdit: (request: CanvasEditRequest) => invoke<SavedViewDocument>("canvas_cards_edit", { request }),
  /** Imports a picked Obsidian `.canvas` file as a new canvas view (W6, 4.6). */
  canvasImport: (path: string) => invoke<SavedViewDocument>("canvas_import", { path }),
  /** Exports a canvas view to a new `.canvas` file at the vault root; returns its path. */
  canvasExport: (viewId: string) => invoke<string>("canvas_export", { viewId }),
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
};
