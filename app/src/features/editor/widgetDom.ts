// What the block widgets (blocks.ts, tableWidget.ts) share.

import type { EditorView } from "@codemirror/view";

/** Moves the cursor to `pos` and focuses the editor, which reveals the source there. */
export function editAt(view: EditorView, pos: number) {
  view.dispatch({ selection: { anchor: pos }, scrollIntoView: true });
  view.focus();
}

export function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}
