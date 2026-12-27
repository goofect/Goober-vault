import { EditorView } from "@codemirror/view";

/** The editor that `element` is part of. `EditorView.findFromDOM` alone takes the first editor
 * inside the element it is given, which for a note's own text is an embed's live editor. */
export function viewAt(element: Element | null): EditorView | null {
  const editor = element?.closest<HTMLElement>(".cm-editor");
  return editor ? EditorView.findFromDOM(editor) : null;
}
