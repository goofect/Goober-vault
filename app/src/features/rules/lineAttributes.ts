// Rule attributes on the editor lines of rendered blocks (W3.3). The attributes are kept
// in a state field and mapped through edits, so they stay on their block while the person
// types; the next index pass sends fresh ones through the live query.

import { type EditorState, type Extension, type Range, StateEffect, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView } from "@codemirror/view";

/** Attributes for the lines `from` to `to` (1-based, inclusive) of the document. */
export interface LineAttributes {
  from: number;
  to: number;
  attributes: Record<string, string>;
}

/** Replaces every rule line attribute in the editor. */
export const setRuleLineAttributes = StateEffect.define<readonly LineAttributes[]>();

function build(state: EditorState, entries: readonly LineAttributes[]): DecorationSet {
  const lines = state.doc.lines;
  const byLine = new Map<number, Record<string, string>>();
  for (const entry of entries) {
    if (!Object.keys(entry.attributes).length) continue;
    const from = Math.max(1, Math.floor(entry.from));
    const to = Math.min(lines, Math.floor(entry.to));
    for (let line = from; line <= to; line++) {
      // An earlier entry keeps its value; the core sends blocks in a stable order.
      byLine.set(line, { ...entry.attributes, ...byLine.get(line) });
    }
  }
  const ranges: Range<Decoration>[] = [...byLine.keys()]
    .sort((a, b) => a - b)
    .map((line) => Decoration.line({ attributes: byLine.get(line)! }).range(state.doc.line(line).from));
  return Decoration.set(ranges);
}

const ruleLineField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, tr) {
    for (const effect of tr.effects) {
      if (effect.is(setRuleLineAttributes)) return build(tr.state, effect.value);
    }
    return tr.docChanged ? value.map(tr.changes) : value;
  },
  provide: (field) => EditorView.decorations.from(field),
});

/** The editor extension that draws rule attributes on block lines. */
export function ruleLineAttributes(): Extension {
  return ruleLineField;
}
