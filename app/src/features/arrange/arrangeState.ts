// The small part of Arrange that loads at startup: whether it is open. The view loads on demand.

import { createSignal } from "solid-js";
import { closeLayoutMaker } from "../workspace/layoutMakerState";

const [open, setOpen] = createSignal(false);

export const arrangeOpen = open;

export function closeArrange() {
  setOpen(false);
}

/** Opens Arrange, or finishes it. It takes the workspace's place, so the layout maker closes. */
export function toggleArrange() {
  if (!open()) closeLayoutMaker();
  setOpen((current) => !current);
}
