// Which of the panels that can stand alone are on screen now. The Files panel and the note leave
// out what has a panel of its own, so nothing is shown twice (REQ-WRK-27).

import { createSignal, onCleanup } from "solid-js";

export type StandalonePanel = "file_tree" | "search" | "tags" | "outline" | "links" | "relations" | "trash";

const [counts, setCounts] = createSignal<Readonly<Partial<Record<StandalonePanel, number>>>>({});

const add = (kind: StandalonePanel, by: number) =>
  setCounts((now) => ({ ...now, [kind]: (now[kind] ?? 0) + by }));

export const panelOnScreen = (kind: StandalonePanel) => (counts()[kind] ?? 0) > 0;

/** Called by a panel while it is made. It counts until the panel is disposed. */
export function markPanelOnScreen(kind: StandalonePanel) {
  add(kind, 1);
  onCleanup(() => add(kind, -1));
}

/** Whether a panel the layout declares has been closed. */
export const panelsClosed = () => !window.dispatchEvent(new CustomEvent("panel:closed", { cancelable: true }));

/** Puts every closed panel back where the layout has it. */
export const reopenPanels = () => void window.dispatchEvent(new CustomEvent("panel:reopen"));

/** Asks the workbench to bring a panel forward. False when there is none to bring. */
export function bringPanelForward(kind: StandalonePanel): boolean {
  return !window.dispatchEvent(new CustomEvent("panel:show", { cancelable: true, detail: { kind } }));
}
