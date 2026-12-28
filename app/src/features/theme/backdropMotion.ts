// Whether the live background moves (REQ-WRK-66): a switch of this device, and still while the
// system asks for less motion and the motion guard is on (REQ-WRK-37).

import { createSignal } from "solid-js";

const KEY = "notes.backdrop.paused";
const [paused, setPaused] = createSignal(localStorage.getItem(KEY) === "yes");
export { paused };

/** Turns the switch over and returns whether the background is now paused. */
export function togglePaused(): boolean {
  const next = !paused();
  if (next) localStorage.setItem(KEY, "yes");
  else localStorage.removeItem(KEY);
  setPaused(next);
  return next;
}
