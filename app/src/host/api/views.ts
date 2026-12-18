// Typed queries, workspace state, saved views, layouts, the keymap and the theme.

import { invoke } from "@tauri-apps/api/core";
import { read, generation, localToday } from "../transport";
import type { KeymapFile, LayoutCopyRequest, LayoutDeleteRequest, LayoutDeleteResult, LayoutDocument, LayoutDraftEditRequest, LayoutDraftEditResult, LayoutMakerEditRequest, LayoutMakerEditResult, LayoutRestoreTextRequest, LayoutTextRead, LayoutUndeleteRequest, LayoutPanelViewRequest, LayoutPanelViewSaveRequest, LayoutRegistry, LayoutSaveRequest, LayoutSaveTextRequest, QueryPage, QueryRequest, QuerySubscription, SavedViewDocument, SavedViewRegistry, SavedViewRequest, SavedViewResult, SavedViewWriteBack, SavedViewWriteBackOutcome } from "../types";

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
  /** Applies one layout-tree edit to unsaved draft text in the core. Nothing is written. */
  layoutEditDraft: (request: LayoutDraftEditRequest) =>
    invoke<LayoutDraftEditResult>("layout_edit_draft", { request }),
  /** A layout file's exact text and revision: the text the maker last read. */
  layoutReadText: (id: string) => read<LayoutTextRead>("layout_read_text", { id }),
  /** The layout maker's write: one core edit applied to the file as it is now. */
  layoutMakerEdit: (request: LayoutMakerEditRequest) =>
    invoke<LayoutMakerEditResult>("layout_maker_edit", { request, generation }),
  /** Undo and redo: exact earlier text, only while the file is at the revision last written. */
  layoutRestoreText: (request: LayoutRestoreTextRequest) =>
    invoke<LayoutDocument>("layout_restore_text", { request, generation }),
  layoutCopy: (request: LayoutCopyRequest) =>
    invoke<LayoutDocument>("layout_copy", { request, generation }),
  /** Moves the layout file to `.notes-app/layouts/.deleted/`; nothing is removed. */
  layoutDelete: (request: LayoutDeleteRequest) =>
    invoke<LayoutDeleteResult>("layout_delete", { request, generation }),
  layoutUndelete: (request: LayoutUndeleteRequest) =>
    invoke<LayoutDocument>("layout_undelete", { request, generation }),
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
};
