// Sidebar width and visibility, apart from the sidebar itself: commands need these at startup,
// and the sidebar's lists load with the workspace.

import { createSignal } from "solid-js";
import { runWorkspaceTransition } from "../workspace/workspaceTransition";

/** The buttons beside the folder's name where the layout does not name its own (REQ-WRK-32). */
export const SIDEBAR_BUTTONS = [{ icon: "new-note", command: "new-note" }, { icon: "commands", command: "palette.open" }] as const;

export const SIDEBAR_MIN_WIDTH = 180;
export const SIDEBAR_MAX_WIDTH = 640;

const [width, setWidth] = createSignal(280);
const [hidden, setHidden] = createSignal(false);
export { hidden as sidebarHidden, width as sidebarWidth };

export function toggleSidebar() {
  runWorkspaceTransition(() => setHidden(!hidden()));
}

export function setSidebarHidden(value: boolean) {
  setHidden(value);
}

export function storeSidebarWidth(px: number) {
  const w = Math.round(Math.min(SIDEBAR_MAX_WIDTH, Math.max(SIDEBAR_MIN_WIDTH, px)));
  setWidth(w);
}

export function restoreSidebarState(restoredWidth: number, restoredHidden: boolean) {
  const w = Number.isFinite(restoredWidth)
    ? Math.round(Math.min(SIDEBAR_MAX_WIDTH, Math.max(SIDEBAR_MIN_WIDTH, restoredWidth)))
    : 280;
  setWidth(w);
  setHidden(restoredHidden);
}
