// One setting of the layout in use, changed from the app. It is written to the layout file.

import { batch } from "solid-js";
import { errorText, host, type LayoutDocument, type LayoutEdit, type LayoutSpec } from "../../host";
import { setState, state } from "../../state/vault";
import { fallbackLayoutRaw } from "./fallbackLayout";

export const activeLayout = () => state.layoutRegistry?.layouts.find((layout) => layout.spec.id === state.activeLayoutId) ?? null;

/** The change to a layout file, and what a new file made from the built-in layout has to hold for
 * the same. With no `members` the built-in layout already is that way. */
export type LayoutChange = { edit: LayoutEdit; members: Record<string, unknown> | null };

let writes: Promise<void> = Promise.resolve();

export function changeLayout(plan: (now: LayoutSpec | undefined) => LayoutChange, refused: string): Promise<void> {
  // One after another, so each starts from what the one before wrote.
  writes = writes.then(() => write(plan, refused)).catch((error: unknown) => {
    setState("error", errorText(error));
  });
  return writes;
}

/** Puts a saved layout in the list, in the order the folder is read in. */
export function putLayout(document: LayoutDocument) {
  const registry = state.layoutRegistry ?? { layouts: [], diagnostics: [] };
  const layouts = [...registry.layouts.filter((layout) => layout.spec.id !== document.spec.id), document];
  layouts.sort((left, right) => (left.spec.id < right.spec.id ? -1 : 1));
  setState("layoutRegistry", { ...registry, layouts });
}

const adopt = (document: LayoutDocument) => batch(() => {
  putLayout(document);
  setState("activeLayoutId", document.spec.id);
});

async function write(plan: (now: LayoutSpec | undefined) => LayoutChange, refused: string) {
  if (!state.vaultKey) return;
  if (state.readOnly) {
    setState("notice", refused);
    return;
  }
  const vaultKey = state.vaultKey;
  const document = activeLayout();
  const { edit, members } = plan(document?.spec);
  if (document) {
    const read = await host.layoutReadText(document.spec.id);
    const result = await host.layoutMakerEdit({ id: document.spec.id, edit, expected_hash: read.hash, base_json: read.text });
    if (state.vaultKey === vaultKey && result.changed) adopt(result.document);
    return;
  }
  if (!members) return;
  // The built-in layout has no file, so the first change makes one that looks the same.
  const layouts = state.layoutRegistry?.layouts ?? [];
  const ids = new Set(layouts.map((layout) => layout.spec.id.toLowerCase()));
  let number = layouts.length + 1;
  while (ids.has(`layout-${number}`)) number += 1;
  const id = `layout-${number}`;
  const { root, docks } = fallbackLayoutRaw() as Record<string, unknown>;
  const text = `${JSON.stringify({ format: 2, id, name: `Layout ${number}`, root, docks, ...members }, null, 2)}\n`;
  const made = await host.layoutSaveText({ id, raw_json: text, expected_hash: null });
  if (state.vaultKey === vaultKey) adopt(made);
}

/** Hides the bar over each note in this layout, or shows it again. */
export const toggleNoteBar = () => changeLayout((now) => {
  const hidden = !now?.note_bar_hidden;
  return { edit: { op: "set_note_bar", hidden }, members: hidden ? { note_bar: "hidden" } : null };
}, "This folder is read-only, so the bar over the note stays as it is.");
