// Kept apart from the panel so asking for one relation loads nothing, and so that changes not yet
// saved are still there when the panel is closed and opened again.
import { createSignal } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import type { Entry } from "./entry";

/** The relation the panel is asked to show. It clears this once it has. */
export const [relationToShow, showRelation] = createSignal<string | null>(null);

/** Changes not yet saved, and the declaration they started from. */
export type Draft = { base: string; entry: Entry };

export const [drafts, setDrafts] = createStore<Record<string, Draft | undefined>>({});

let folder: string | null = null;
/** Drafts belong to one folder: another one starts with none. */
export function keepDraftsFor(vaultKey: string | null) {
  if (vaultKey === folder) return;
  folder = vaultKey;
  setDrafts(reconcile({}));
}
