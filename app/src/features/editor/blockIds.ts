// In an embed, the `^id` that names a block is machinery: it is left out until the cursor
// is on its line, as Obsidian does.

import { RangeSetBuilder } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin, type DecorationSet, type ViewUpdate } from "@codemirror/view";

const BLOCK_ID = /(^|[ \t]+)\^[A-Za-z0-9-]+[ \t]*$/;

function hidden(view: EditorView): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  const { doc, selection } = view.state;
  const at = view.hasFocus ? doc.lineAt(selection.main.head).number : 0;
  for (let n = 1; n <= doc.lines; n++) {
    const line = doc.line(n);
    const found = n === at ? null : BLOCK_ID.exec(line.text);
    if (found) builder.add(line.from + found.index, line.to, Decoration.replace({}));
  }
  return builder.finish();
}

export const hideBlockIds = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) { this.decorations = hidden(view); }
    update(update: ViewUpdate) {
      if (update.docChanged || update.selectionSet || update.focusChanged) this.decorations = hidden(update.view);
    }
  },
  { decorations: (plugin) => plugin.decorations },
);
