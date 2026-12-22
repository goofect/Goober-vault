// The space that fills the window for now, by area and group. It is never saved (REQ-WRK-28).

import { createSignal } from "solid-js";

const [filled, setFilled] = createSignal<{ areaId: string; groupId: string } | null>(null);
export const filledSpace = filled;
export const setFilledSpace = setFilled;

/** Lets a space fill the window, or shows them all again. Without a panel it is the focused one. */
export function toggleFill(panelId?: string) {
  window.dispatchEvent(new CustomEvent("workspace:fill", { detail: { panelId } }));
}
