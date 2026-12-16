// Finds the note editor the Reference panel follows, and inserts citations into it.
// The panel lives outside the editor, so it looks the editor up in the DOM: the one
// the person typed in last, or else the open note's.

import { EditorView } from "@codemirror/view";
import { state } from "../../state/vault";

let lastFocused: HTMLElement | null = null;

function remember(event: FocusEvent) {
  const target = event.target;
  if (!(target instanceof HTMLElement)) return;
  const editor = target.closest<HTMLElement>(".cm-editor");
  if (editor?.closest("[data-note-path]")) lastFocused = editor;
}

let listening = false;

/** Starts tracking which note editor was focused last. */
export function trackEditorFocus() {
  if (listening) return;
  listening = true;
  document.addEventListener("focusin", remember, true);
}

export function stopTrackingEditorFocus() {
  if (!listening) return;
  listening = false;
  document.removeEventListener("focusin", remember, true);
}

export interface NoteEditor {
  view: EditorView;
  path: string;
}

function editorAt(element: HTMLElement | null): NoteEditor | null {
  if (!element?.isConnected) return null;
  const view = EditorView.findFromDOM(element);
  const path = element.closest<HTMLElement>("[data-note-path]")?.dataset.notePath;
  return view && path ? { view, path } : null;
}

/** The editor the panel follows, or null when no note is open in an editor. */
export function currentNoteEditor(): NoteEditor | null {
  const recent = editorAt(lastFocused);
  if (recent) return recent;
  if (!state.current) return null;
  for (const pane of document.querySelectorAll<HTMLElement>("[data-note-path]")) {
    if (pane.dataset.notePath !== state.current) continue;
    const found = editorAt(pane.querySelector<HTMLElement>(".cm-editor"));
    if (found) return found;
  }
  return null;
}

/** What the suggestion request needs from the editor: its text, cursor line, selection. */
export function editorContext(view: EditorView) {
  const { main } = view.state.selection;
  return {
    doc: view.state.doc,
    cursorLine: view.state.doc.lineAt(main.head).number,
    selection: main.empty ? "" : view.state.sliceDoc(main.from, main.to),
  };
}

/** Inserts text at the selection. `block` puts it on lines of its own (excerpts). */
export function insertIntoEditor(view: EditorView, text: string, block = false) {
  const { main } = view.state.selection;
  let insert = text;
  if (block) {
    const before = view.state.doc.lineAt(main.from);
    const after = view.state.doc.lineAt(main.to);
    const atStart = main.from === before.from;
    const atEnd = main.to === after.to;
    insert = `${atStart ? "" : "\n\n"}${text}${atEnd && after.number === view.state.doc.lines ? "\n" : "\n\n"}`;
  }
  view.dispatch({
    changes: { from: main.from, to: main.to, insert },
    selection: { anchor: main.from + insert.length },
    scrollIntoView: true,
    userEvent: "input.paste",
  });
  view.focus();
}
