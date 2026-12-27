// Kept apart from the dialog so that its code loads on demand.
import { createSignal } from "solid-js";

export const [insertViewOpen, setInsertViewOpen] = createSignal(false);
