import { sidebarWidth } from "../../sidebar/sidebarState";
import { FALLBACK_PANEL_IDS } from "../fallbackLayout";

export const NOTE_PANEL = FALLBACK_PANEL_IDS.note;
export const FALLBACK_EDITOR_MINIMUM_SHARE = 1 / 3;
export const FILE_TREE_COMPONENT = "file-tree";
export const NOTE_COMPONENT = "note";
export const RECORD_COMPONENT = "record";

export function fallbackDockSize(width: number, maximumShare = 1 / 3): number {
  return Math.max(0.05, Math.min(maximumShare, sidebarWidth() / Math.max(1, width)));
}

/** A strip in a column is as high as the names on it. */
export const STRIP_HEIGHT = 40;
