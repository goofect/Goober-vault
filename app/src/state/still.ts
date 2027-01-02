// Whether things that move hold still, as a signal: the system asks for less motion while the guard
// is on (REQ-WRK-37), and either can change while the app is open.

import { createSignal, onCleanup, onMount } from "solid-js";
import { holdStill } from "./guards";

export function createStill(): () => boolean {
  const [still, setStill] = createSignal(holdStill());
  onMount(() => {
    const asked = window.matchMedia?.("(prefers-reduced-motion: reduce)");
    const look = () => setStill(holdStill());
    // The guard is a root attribute, so a command that turns it over is seen here.
    const observer = new MutationObserver(look);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-guard-motion"] });
    asked?.addEventListener?.("change", look);
    onCleanup(() => {
      observer.disconnect();
      asked?.removeEventListener?.("change", look);
    });
  });
  return still;
}
