// The space that fills the window for now, by area and group. It is never saved (REQ-WRK-28).

import { createSignal } from "solid-js";

const [filled, setFilled] = createSignal<{ areaId: string; groupId: string } | null>(null);
export const filledSpace = filled;
export const setFilledSpace = setFilled;

/** Which sides of the window are open now. One that the layout does not have is left out. */
const [sideShown, setSideShown] = createSignal<Readonly<Partial<Record<"left" | "right" | "bottom" | "top", boolean>>>>({});
export { setSideShown, sideShown };

/** Folds the dock on that side of the window to its strip, or opens it. */
export function toggleSide(side: "left" | "right" | "bottom") {
  window.dispatchEvent(new CustomEvent("workspace:side", { detail: { side } }));
}

/** Folds a space to a strip, or opens it. Without a panel it is the space used last. */
export function toggleFold(panelId?: string) {
  window.dispatchEvent(new CustomEvent("workspace:fold", { detail: { panelId } }));
}

/** Lets a space fill the window, or shows them all again. Without a panel it is the space used last. */
export function toggleFill(panelId?: string) {
  window.dispatchEvent(new CustomEvent("workspace:fill", { detail: { panelId } }));
}
