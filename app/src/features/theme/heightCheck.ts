// Draws a small note out of sight and measures its lines with the cursor in each of them.
// Live Preview reveals a line's syntax there, and a line that grew would move the text
// under the reader (REQ-WRK-14).

import { EditorState } from "@codemirror/state";
import { Decoration, EditorView } from "@codemirror/view";
import { noteEditorExtensions } from "../editor/extensions";
import { focusEffect } from "../editor/livePreview";
import { renderedLineBoxHeights } from "./lineBoxes";

const SAMPLE = [
  "# Alpha heading",
  "## Beta heading",
  "### Gamma heading",
  "#### Delta heading",
  "##### Epsilon heading",
  "###### Zeta heading",
  "",
  "Text **strong**, *emphasis*, `code`, ==mark==, #topic and [[linked]] words.",
  "> quoted *text*",
  "",
  "- item one",
  "- [ ] task entry",
  "1. [web](https://example.test)",
  "",
  "Last line.",
].join("\n");

/** Tags past this many are not measured one by one. */
const MAX_TAGS = 24;

/** The style tags a stylesheet names, as `[data-style~="name"]` or `[data-look~="name"]`. */
export function styleTagsIn(css: string): string[] {
  const names = [...css.matchAll(/data-(?:style|look)\s*[~|^$*]?=\s*["']?([a-z][a-z0-9-]{0,31})/g)].map((match) => match[1]);
  return [...new Set(names)].slice(0, MAX_TAGS);
}

const inert = () => {};

function drawSample(tag: string | undefined): { view: EditorView; remove: () => void } {
  const pane = document.createElement("div");
  pane.dataset.part = "pane";
  pane.dataset.panelKind = "editor";
  pane.inert = true;
  pane.setAttribute("aria-hidden", "true");
  // Wide enough that text never wraps, whatever its size: a wrap is not a moved line.
  pane.style.cssText = "position:fixed;top:0;left:-30000px;width:20000px;height:4000px";
  const editor = document.createElement("div");
  editor.className = "editor";
  editor.dataset.part = "editor";
  if (tag) editor.dataset.style = editor.dataset.look = tag;
  pane.append(editor);
  (document.querySelector('[data-part="workbench"]') ?? document.body).append(pane);
  const tagged = Decoration.line({ attributes: { "data-style": tag ?? "" } });
  const view = new EditorView({
    parent: editor,
    state: EditorState.create({
      doc: SAMPLE,
      extensions: [
        noteEditorExtensions({ onEdit: inert, undo: () => false, redo: () => false, onSave: inert, onBlur: inert, onFollowLink: inert }),
        tag
          ? EditorView.decorations.of((shown) => Decoration.set(
              Array.from({ length: shown.state.doc.lines }, (_, line) => tagged.range(shown.state.doc.line(line + 1).from)),
            ))
          : [],
      ],
    }),
  });
  return {
    view,
    remove: () => {
      view.destroy();
      pane.remove();
    },
  };
}

/** Heights of the sample's lines, once for each place the cursor can be. */
function heightsByCursor(tag: string | undefined): number[][] {
  const { view, remove } = drawSample(tag);
  try {
    const measured = [renderedLineBoxHeights(view.contentDOM)];
    // Syntax shows only in a focused editor; this one says it is, and takes no focus.
    view.dispatch({ effects: focusEffect(true) });
    for (let number = 1; number <= view.state.doc.lines; number += 1) {
      const line = view.state.doc.line(number);
      for (const anchor of [line.from, line.to]) {
        // From the end the whole line is selected, which reveals all its inline syntax.
        view.dispatch({ selection: { anchor: line.from, head: anchor } });
        measured.push(renderedLineBoxHeights(view.contentDOM));
      }
    }
    return measured;
  } finally {
    remove();
  }
}

const moves = (measured: number[][]) =>
  measured.some((heights) =>
    heights.length !== measured[0].length || heights.some((height, line) => Math.abs(height - measured[0][line]) > 0.01));

/** True when `sheet`, already applied, makes a line change height with the cursor. */
export function lineHeightsMove(css: string, sheet: CSSStyleSheet): boolean {
  const tags = [undefined, ...styleTagsIn(css)];
  const moving = tags.findIndex((tag) => moves(heightsByCursor(tag)));
  if (moving < 0) return false;
  // Lines that also move without the file are not the file's doing.
  sheet.disabled = true;
  try {
    return !moves(heightsByCursor(tags[moving]));
  } finally {
    sheet.disabled = false;
  }
}
