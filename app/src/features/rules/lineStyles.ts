// Typed rule styles on editor lines. They stay mapped through edits and are refreshed
// by the live query when a note or its rule files change.

import { type EditorState, type Extension, type Range, StateEffect, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView } from "@codemirror/view";
import { ruleStyleAttribute } from "./styleTokens";

export interface LineStyles {
  from: number;
  to: number;
  variables: Record<string, string>;
}

export const setRuleLineStyles = StateEffect.define<readonly LineStyles[]>();

function build(state: EditorState, entries: readonly LineStyles[]): DecorationSet {
  const lines = state.doc.lines;
  const byLine = new Map<number, Record<string, string>>();
  for (const entry of entries) {
    if (!Object.keys(entry.variables).length) continue;
    const from = Math.max(1, Math.floor(entry.from));
    const to = Math.min(lines, Math.floor(entry.to));
    for (let line = from; line <= to; line++) {
      // Earlier block entries win if a live parse reports overlapping ranges.
      byLine.set(line, { ...entry.variables, ...byLine.get(line) });
    }
  }
  const ranges: Range<Decoration>[] = [...byLine.keys()]
    .sort((a, b) => a - b)
    .map((line) => Decoration.line({ attributes: { style: ruleStyleAttribute(byLine.get(line)!) } }).range(state.doc.line(line).from));
  return Decoration.set(ranges);
}

const ruleLineField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, tr) {
    for (const effect of tr.effects) {
      if (effect.is(setRuleLineStyles)) return build(tr.state, effect.value);
    }
    return tr.docChanged ? value.map(tr.changes) : value;
  },
  provide: (field) => EditorView.decorations.from(field),
});

export function ruleLineStyles(): Extension {
  return ruleLineField;
}
