// Keys in a list. Tab and Shift+Tab: an item goes under the one above it, or out beside its parent.
// Markdown nests an item only when it starts where its parent's text starts, and lets a numbered
// list start right under text only at 1. So the indent and the numbers change together.

import { insertNewlineContinueMarkupCommand } from "@codemirror/lang-markdown";
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { type ChangeSpec, countColumn, type EditorState, type Line, Prec } from "@codemirror/state";
import { type Command, keymap } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";
import { frontmatterEnd } from "./livePreview";

/** Enter continues a list, and on an empty item leaves its level. The key that comes with
 *  `markdown()` puts a gap in the list first. */
export const listEnter = Prec.high(keymap.of([
  { key: "Enter", run: insertNewlineContinueMarkupCommand({ nonTightLists: false }) },
]));

/** Moves the selected items, each with what is under it. Leaves the key alone when the selection
 *  holds text outside a list, or when no item starts in it. */
function moveItems(deeper: boolean): Command {
  return (view) => {
    let { state } = view;
    if (state.readOnly) return false;
    const { ranges } = state.selection;
    if (ranges[0]!.from < frontmatterEnd(state)) return false;
    let changes = state.changes();
    let [inList, moved] = [false, false];
    // A move keeps the lines, so their numbers stay good from one move to the next.
    let n = 0;
    for (const range of ranges) {
      const last = state.doc.lineAt(range.to).number;
      for (n = Math.max(n, state.doc.lineAt(range.from).number); n <= last; n++) {
        const item = itemOn(state, state.doc.line(n));
        if (item === "none") return false;
        if (item === "inside") continue;
        inList = true;
        // Neighbours move together, so a long list is read again once, not once for each item.
        const items = [item];
        for (let next = beside(item, "nextSibling"); next && next.from <= state.doc.line(last).to; next = beside(next, "nextSibling")) items.push(next);
        const end = state.doc.lineAt(items.at(-1)!.to).number;
        const move = deeper ? indent(state, items) : outdent(state, items);
        if (move || deeper) n = end;
        if (!move) continue;
        moved = true;
        const step = state.changes(move);
        changes = changes.compose(step);
        state = state.update({ changes: step }).state;
      }
    }
    if (!inList || (!moved && !deeper)) return false;
    if (moved) view.dispatch({ changes, scrollIntoView: true, userEvent: deeper ? "input.indent" : "delete.dedent" });
    return true;
  };
}

/** An item with nothing above it to go under stays where it is. */
export const indentListItems = moveItems(true);
export const outdentListItems = moveItems(false);

/** The outermost item that starts on a line, or whether the line is inside an item at all. */
function itemOn(state: EditorState, line: Line): SyntaxNode | "inside" | "none" {
  const start = /^[\s>]*/.exec(line.text)![0].length;
  if (start === line.length) return "inside";
  let found: SyntaxNode | "inside" | "none" = "none";
  const tree = ensureSyntaxTree(state, state.doc.length, 100) ?? syntaxTree(state);
  for (let node: SyntaxNode | null = tree.resolveInner(line.from + start, 1); node; node = node.parent) {
    if (node.name !== "ListItem") continue;
    if (node.from >= line.from) found = node;
    else if (found === "none") found = "inside";
  }
  return found;
}

/** Where an item goes. Without a number it keeps the one it has. */
interface Place {
  item: SyntaxNode;
  column: number;
  number?: number;
}

function indent(state: EditorState, items: SyntaxNode[]): ChangeSpec[] | null {
  const above = beside(items[0]!, "prevSibling") ?? lastItem(beside(items[0]!.parent!, "prevSibling")) ?? items.shift()!;
  if (!items.length) return null;
  const sibling = lastItem(beside(above, "lastChild"));
  const column = sibling ? columnOf(state, sibling) : textColumn(state, above);
  const number = numberAfter(state, sibling, items[0]!);
  return [
    ...items.flatMap((item, i) => place(state, { item, column, number: number + i }, sibling)),
    ...itemsAfter(state, items.at(-1)!, numberOf(state, items[0]!)).flatMap((next) => place(state, next)),
  ];
}

function outdent(state: EditorState, items: SyntaxNode[]): ChangeSpec[] | null {
  const parent = items[0]!.parent!.parent;
  if (parent?.name !== "ListItem") return null;
  const number = numberAfter(state, parent, items[0]!);
  const moved = items.map((item, i) => ({ item, column: columnOf(state, parent), number: number + i }));
  const changes = moved.flatMap((to) => place(state, to));
  if (number > 1) changes.push(...itemsAfter(state, parent, number + items.length).flatMap((next) => place(state, next)));
  // The items below the last one now follow its text, so they go under it.
  const last = moved.at(-1)!;
  const below = beside(last.item, "nextSibling");
  if (!below) return changes;
  const by = textShift(state, last);
  const text = textColumn(state, last.item) + by;
  const child = lastItem(beside(last.item, "lastChild"));
  for (const next of itemsAfter(state, last.item, numberAfter(state, child, below))) {
    const column = child ? columnOf(state, child) + by : Math.min(Math.max(next.column, text), text + 3);
    changes.push(...place(state, { ...next, column }));
  }
  return changes;
}

/** The rest of the list after `item`, numbered from `number` as far as it counted on from `item`. */
function itemsAfter(state: EditorState, item: SyntaxNode, number: number): Place[] {
  const out: Place[] = [];
  let last = numberOf(state, item);
  for (let next = beside(item, "nextSibling"); next; next = beside(next, "nextSibling")) {
    last = numberOf(state, next) === last + 1 ? last + 1 : NaN;
    out.push({ item: next, column: columnOf(state, next), number: last ? number++ : undefined });
  }
  return out;
}

/** The edits that put an item in its place and keep the lines under it in step with its text. */
function place(state: EditorState, to: Place, like: SyntaxNode | null = null): ChangeSpec[] {
  const { item, column } = to;
  const line = state.doc.lineAt(item.from);
  const tabs = !!like && state.sliceDoc(state.doc.lineAt(like.from).from, like.from).includes("\t");
  const changes = setColumn(state, item, line, () => column, tabs);
  const mark = newMark(state, to);
  if (mark !== markOf(state, item)) changes.push({ from: item.from, to: item.from + markOf(state, item).length, insert: mark });
  const by = textShift(state, to);
  if (!by) return changes;
  for (let n = line.number + 1; n <= state.doc.lineAt(item.to).number; n++) {
    changes.push(...setColumn(state, item, state.doc.line(n), (column) => column + by));
  }
  return changes;
}

/** Changes the space before a line's text, after the `>` marks of the quotes around the item. */
function setColumn(state: EditorState, item: SyntaxNode, line: Line, move: (column: number) => number, tabs = false): ChangeSpec[] {
  if (!line.text.trim()) return [];
  let quotes = 0;
  for (let node = item.parent; node; node = node.parent) if (node.name === "Blockquote") quotes++;
  const start = new RegExp(`^(?: {0,3}> ?){0,${quotes}}`).exec(line.text)![0].length;
  const head = line.text.slice(0, start + /^\s*/.exec(line.text.slice(start))![0].length);
  const columns = (text: string) => countColumn(text, state.tabSize);
  const column = move(columns(head));
  let kept = head;
  while (kept.length > start && columns(kept) > column) kept = kept.slice(0, -1);
  let lead = kept;
  while (columns(lead) < column) lead += (tabs || head.includes("\t")) && columns(`${lead}\t`) <= column ? "\t" : " ";
  return lead === head ? [] : [{ from: line.from + kept.length, to: line.from + head.length, insert: lead.slice(kept.length) }];
}

/** How far an item's text, and so what is under it, moves. */
function textShift(state: EditorState, to: Place): number {
  return to.column + newMark(state, to).length - columnOf(state, to.item) - markOf(state, to.item).length;
}

function newMark(state: EditorState, { item, number }: Place): string {
  const mark = markOf(state, item);
  return number && numberOf(state, item) >= 0 ? number + mark.slice(-1) : mark;
}

function markOf(state: EditorState, item: SyntaxNode): string {
  const { from, to } = item.firstChild!;
  return state.sliceDoc(from, to);
}

/** An ordered item's number, or NaN. */
function numberOf(state: EditorState, item: SyntaxNode): number {
  return parseInt(markOf(state, item), 10);
}

/** The number of an item put after `before`: the next one in the same kind of list, or 1. */
function numberAfter(state: EditorState, before: SyntaxNode | null, item: SyntaxNode): number {
  const same = before && numberOf(state, item) >= 0 && markOf(state, before).slice(-1) === markOf(state, item).slice(-1);
  return same ? numberOf(state, before) + 1 : 1;
}

function columnOf(state: EditorState, item: SyntaxNode): number {
  return countColumn(state.sliceDoc(state.doc.lineAt(item.from).from, item.from), state.tabSize);
}

/** Where an item's text starts: after one to four spaces, or one when there is no text or more space. */
function textColumn(state: EditorState, item: SyntaxNode): number {
  const line = state.doc.lineAt(item.from);
  const before = line.text.slice(0, item.firstChild!.to - line.from);
  const space = /^[ \t]*(?=\S)/.exec(line.text.slice(before.length))?.[0] ?? "";
  const from = countColumn(before, state.tabSize);
  const to = countColumn(before + space, state.tabSize);
  return to > from && to <= from + 4 ? to : from + 1;
}

/** A neighbour or child, past the `>` marks that a quote puts between them. */
function beside(node: SyntaxNode, step: "nextSibling" | "prevSibling" | "lastChild"): SyntaxNode | null {
  let next = node[step];
  while (next?.name === "QuoteMark") next = next[step === "nextSibling" ? step : "prevSibling"];
  return next;
}

/** The last item of a list, or null for anything else. */
function lastItem(list: SyntaxNode | null): SyntaxNode | null {
  return list?.name === "OrderedList" || list?.name === "BulletList" ? beside(list, "lastChild") : null;
}
