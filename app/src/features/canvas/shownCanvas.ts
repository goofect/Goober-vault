// Kept apart from the dialog so the canvas loads on demand (D80).
import { createSignal } from "solid-js";

export const [shownCanvas, setShownCanvas] = createSignal<{ viewId: string; name: string } | null>(null);
