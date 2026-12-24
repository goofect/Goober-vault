// The small part of Arrange that loads at startup: whether it is open. The view loads on demand.

import { createSignal } from "solid-js";
import { state } from "../../state/vault";

const [open, setOpen] = createSignal(false);

export const arrangeOpen = open;

export function closeArrange() {
  setOpen(false);
}

/** Opens Arrange, or finishes it. It takes the workspace's place. */
export function toggleArrange() {
  setOpen((current) => !current);
}

/** Opens a layout's file in the JSON editor (REQ-WRK-25). The editor takes Arrange's place. */
export function editLayoutJson(layoutId: string | null = state.activeLayoutId) {
  closeArrange();
  window.dispatchEvent(new CustomEvent("workspace:layout-edit", { detail: { layoutId } }));
}
