// Kept apart from the panel, so that changes not yet saved are still there when it is closed and
// opened again.
import { createStore, reconcile } from "solid-js/store";

/** A file's text with changes not yet saved, and the revision they started from. */
export type Draft = { base: string | null; text: string };

export const [drafts, setDrafts] = createStore<Record<string, Draft | undefined>>({});

let folder: string | null = null;
/** Drafts belong to one folder: another one starts with none. */
export function keepDraftsFor(vaultKey: string | null) {
  if (vaultKey === folder) return;
  folder = vaultKey;
  setDrafts(reconcile({}));
}
