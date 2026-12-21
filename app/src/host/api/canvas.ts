// Canvas edits, import and export (W6). Kept out of `host` so these calls load with the
// canvas screens instead of the entry bundle; only the canvas feature imports them.

import { invoke } from "@tauri-apps/api/core";
import type { CanvasEditRequest, CanvasMoveRequest, SavedViewDocument } from "../types";

export const canvasApi = {
  /** Moves canvas cards; only coordinates change, and a stale hash conflicts. */
  canvasCardsMove: (request: CanvasMoveRequest) => invoke<SavedViewDocument>("canvas_cards_move", { request }),
  /** Adds and removes canvas cards; the core picks IDs and note identities. */
  canvasCardsEdit: (request: CanvasEditRequest) => invoke<SavedViewDocument>("canvas_cards_edit", { request }),
  /** Imports a picked Obsidian `.canvas` file as a new canvas view (REQ-COL-04). */
  canvasImport: (path: string) => invoke<SavedViewDocument>("canvas_import", { path }),
  /** Exports a canvas view to a new `.canvas` file at the vault root; returns its path. */
  canvasExport: (viewId: string) => invoke<string>("canvas_export", { viewId }),
};
