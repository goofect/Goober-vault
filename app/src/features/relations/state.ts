// Kept apart from the panel so asking for one relation loads nothing.
import { createSignal } from "solid-js";

/** The relation the panel is asked to show. It clears this once it has. */
export const [relationToShow, showRelation] = createSignal<string | null>(null);
