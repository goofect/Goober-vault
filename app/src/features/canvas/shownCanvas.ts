// Kept apart from the dialog so the canvas loads on demand (D80).
import { createSignal } from "solid-js";
import type { SavedViewKind } from "../../host";

/** The saved view shown over the window. Without a kind it is a canvas. */
export const [shownCanvas, setShownCanvas] = createSignal<{ viewId: string; name: string; kind?: SavedViewKind } | null>(null);
