// Spike prototype for the D23 decoration rules (7.5): block decorations from a
// StateField, immutable widgets reused through eq(), hidden inline markers as atomic
// ranges, and the composing line left alone during IME input. Not shipped.

import { RangeSetBuilder, StateField, type EditorState, type Extension } from "@codemirror/state";
import {
  Decoration,
  EditorView,
  ViewPlugin,
  WidgetType,
  type DecorationSet,
  type ViewUpdate,
} from "@codemirror/view";

/** Counts DOM construction, so a test can see `eq()` reuse. */
export const widgetStats = { created: 0 };

/** A block embed line `![[target]]`, shown as a widget. Immutable: equal targets are
 *  the same widget, so CodeMirror keeps the existing DOM. */
class EmbedWidget extends WidgetType {
  constructor(readonly target: string) {
    super();
  }
  override eq(other: EmbedWidget): boolean {
    return other.target === this.target;
  }
  toDOM(): HTMLElement {
    widgetStats.created++;
    const element = document.createElement("div");
    element.className = "spike-embed";
    element.textContent = `Embed: ${this.target}`;
    return element;
  }
  override get estimatedHeight(): number {
    return 24;
  }
}

const EMBED_LINE = /^!\[\[([^\]]+)\]\]\s*$/;

function blockDecorations(state: EditorState): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  for (let n = 1; n <= state.doc.lines; n++) {
    const line = state.doc.line(n);
    const match = EMBED_LINE.exec(line.text);
    if (match) {
      builder.add(line.from, line.to, Decoration.replace({ widget: new EmbedWidget(match[1]!), block: true }));
    }
  }
  return builder.finish();
}

/** Block and multi-line decorations come from a StateField, never a ViewPlugin, so
 *  CodeMirror knows block heights before layout (D23). Unchanged documents keep the set;
 *  edits map it, and only lines the edit touched are rebuilt. */
export const blockField = StateField.define<DecorationSet>({
  create: blockDecorations,
  update(decorations, tr) {
    if (!tr.docChanged) return decorations;
    // Spike simplification: rebuild on change. eq() keeps the DOM for unchanged widgets.
    return blockDecorations(tr.state);
  },
  provide: (field) => EditorView.decorations.from(field),
});

const STRONG = /\*\*([^*\n]+)\*\*/g;
const hidden = Decoration.replace({});

function inlineMarkers(view: EditorView): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  const head = view.state.selection.main.head;
  const cursorLine = view.state.doc.lineAt(head).number;
  for (const { from, to } of view.visibleRanges) {
    for (let pos = from; pos <= to; ) {
      const line = view.state.doc.lineAt(pos);
      // Markers show on the line the selection touches (D6).
      if (line.number !== cursorLine) {
        for (const match of line.text.matchAll(STRONG)) {
          const start = line.from + match.index!;
          const end = start + match[0].length;
          builder.add(start, start + 2, hidden);
          builder.add(end - 2, end, hidden);
        }
      }
      pos = line.to + 1;
    }
  }
  return builder.finish();
}

/** Inline markers: viewport-bounded, hidden markers registered as atomic ranges so the
 *  cursor steps over them. While an IME composition is active the set is only mapped,
 *  never rebuilt, so the composing line's DOM is not touched (D23). */
export const inlinePlugin = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) {
      this.decorations = inlineMarkers(view);
    }
    update(update: ViewUpdate) {
      if (update.view.composing || update.view.compositionStarted) {
        this.decorations = this.decorations.map(update.changes);
        return;
      }
      if (update.docChanged || update.viewportChanged || update.selectionSet) {
        this.decorations = inlineMarkers(update.view);
      }
    }
  },
  {
    decorations: (plugin) => plugin.decorations,
    provide: (plugin) =>
      EditorView.atomicRanges.of((view) => view.plugin(plugin)?.decorations ?? Decoration.none),
  },
);

export function spikeDecorations(): Extension[] {
  return [blockField, inlinePlugin];
}
