// Keyboard formatting: emphasis marks around the selection, and the task box of a line.

import { EditorSelection } from "@codemirror/state";
import type { Command } from "@codemirror/view";
import { statusesOf, toggledStatus } from "./livePreview";

/** Adds `mark` (`*` or `**`) around each selection, or takes it off. A cursor steps over a closing one. */
export function toggleMark(mark: "*" | "**"): Command {
  return (view) => {
    const { state } = view;
    if (state.readOnly) return false;
    const n = mark.length;
    /** Whether the run of stars this long holds the mark: `**` alone is bold, not italic. */
    const holds = (run: number) => (n === 1 ? run % 2 === 1 : run >= 2);
    const stars = (text: string) => /^\**/.exec(text)![0].length;
    const reversed = (text: string) => [...text].reverse().join("");
    /** Whether the mark is open at a cursor: an odd number of them before it on its line. */
    const opened = (at: number) => {
      const line = state.sliceDoc(state.doc.lineAt(at).from, at);
      // Escaped stars and stars with a space on both sides, such as a bullet, mark nothing.
      const runs = line.replace(/\\\*|(^|\s)\*+(?=\s|$)/g, " ").match(/\*+/g) ?? [];
      return runs.filter((run) => holds(run.length)).length % 2 === 1;
    };
    view.dispatch(state.update(state.changeByRange(({ from, to }) => {
      const before = stars(reversed(state.sliceDoc(Math.max(0, from - 3), from)));
      const after = stars(state.sliceDoc(to, to + 3));
      if (holds(Math.min(before, after))) {
        return {
          changes: [{ from: from - n, to: from }, { from: to, to: to + n }],
          range: EditorSelection.range(from - n, to - n),
        };
      }
      // At the end of the marked text, the key ends it, as the same key began it.
      if (from === to && holds(after) && opened(from)) return { range: EditorSelection.cursor(from + n) };
      const text = state.sliceDoc(from, to);
      if (text.length >= 2 * n && holds(Math.min(stars(text), stars(reversed(text))))) {
        return {
          changes: [{ from, to: from + n }, { from: to - n, to }],
          range: EditorSelection.range(from, to - 2 * n),
        };
      }
      return {
        changes: [{ from, insert: mark }, { from: to, insert: mark }],
        range: EditorSelection.range(from + n, to + n),
      };
    }), { userEvent: "input.format", scrollIntoView: true }));
    return true;
  };
}

/** Completes or reopens the task on each selected line, by the same rule as its box. */
export const toggleTaskLines: Command = (view) => {
  const { state } = view;
  if (state.readOnly) return false;
  const changes = new Map<number, { from: number; to: number; insert: string }>();
  for (const range of state.selection.ranges) {
    for (let at = range.from; at <= range.to;) {
      const line = state.doc.lineAt(at);
      const task = /^(\s*(?:>\s*)*(?:[-*+]|\d+[.)])\s+\[)([^\n])\](?=\s|$)/u.exec(line.text);
      const next = task && toggledStatus(statusesOf(state), task[2]!);
      if (task && next !== null) {
        const from = line.from + task[1]!.length;
        changes.set(from, { from, to: from + task[2]!.length, insert: next! });
      }
      at = line.to + 1;
    }
  }
  if (!changes.size) return false;
  view.dispatch(state.update({ changes: [...changes.values()], userEvent: "input.task" }));
  return true;
};
