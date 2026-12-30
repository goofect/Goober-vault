// Edits to a Markdown table's text (REQ-EDT-23): where each cell is, and the smallest changes
// that write one cell or add and remove rows and columns. No DOM here. Every position is an
// editor position, read from the current text each time, so nothing is kept that could go stale.
//
// Lezer says which lines are a table and where each row starts after its `> ` or indentation.
// Cells are split as Comrak splits them (spec/table-cells.json holds both to it).

import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { ChangeSet, type EditorState, StateEffect, StateField, Text, type Transaction } from "@codemirror/state";
import type { SyntaxNode, Tree } from "@lezer/common";

export interface Span { from: number; to: number }

export interface Cell extends Span {
  /** Everything between the cell's bars; `from` and `to` leave out the padding. */
  slot: Span;
}

export interface Row extends Span {
  /** What the line has before the row: quote marks and indentation. */
  prefix: string;
  cells: Cell[];
  /** The row starts with a bar. */
  led: boolean;
  /** The row ends with a bar; `end` is just after it, or after the last cell's text. */
  closed: boolean;
  end: number;
}

export interface Table extends Span {
  /** The header, then the body. The line of dashes is `delimiter`. */
  rows: Row[];
  delimiter: Row;
  columns: number;
}

export interface CellPlace { row: number; col: number }
export interface Change extends Span { insert: string }

const isSpace = (char: string | undefined) => char === " " || char === "\t";

/** Splits a row's text. A backslash takes the next character with it, so a bar after an odd
 *  number of backslashes is text and one after an even number ends the cell. */
export function splitRow(text: string, base = 0): Omit<Row, "prefix"> {
  const bars: number[] = [];
  for (let i = 0; i < text.length; i++) {
    if (text[i] === "\\") i++;
    else if (text[i] === "|") bars.push(i);
  }
  let end = text.length;
  while (end > 0 && isSpace(text[end - 1])) end--;
  const led = bars[0] === 0;
  const closed = bars.length > 0 && bars.at(-1) === end - 1;
  const edges = [...(led ? [] : [-1]), ...bars, ...(closed ? [] : [text.length])];
  const cells: Cell[] = [];
  for (let k = 0; k + 1 < edges.length; k++) {
    const slot = { from: edges[k]! + 1, to: edges[k + 1]! };
    let { from, to } = slot;
    while (from < to && isSpace(text[from])) from++;
    while (to > from && isSpace(text[to - 1])) to--;
    // Text goes one space in, where there is one.
    if (from === to) from = to = Math.min(slot.from + 1, slot.to);
    cells.push({ from: base + from, to: base + to, slot: { from: base + slot.from, to: base + slot.to } });
  }
  return { from: base, to: base + text.length, cells, led, closed, end: base + end };
}

function readRow(doc: Text, at: number): Row {
  const line = doc.lineAt(at);
  return { prefix: line.text.slice(0, at - line.from), ...splitRow(line.text.slice(at - line.from), at) };
}

/** A parse that reaches the end of the table at `pos`, so that typing in a long note does not
 *  leave a table half read, which would take the text box away. */
export function treeThrough(state: EditorState, pos: number): Tree {
  let line = state.doc.lineAt(Math.min(pos, state.doc.length));
  while (line.number < state.doc.lines && line.text.trim()) line = state.doc.line(line.number + 1);
  return ensureSyntaxTree(state, line.to, 200) ?? syntaxTree(state);
}

/** The table on the line at `pos`, or null. */
export function tableAt(state: EditorState, pos: number): Table | null {
  const line = state.doc.lineAt(Math.min(pos, state.doc.length));
  let node: SyntaxNode | null = null;
  treeThrough(state, pos).iterate({
    from: line.from,
    to: line.to,
    enter: (n) => {
      if (n.name === "Table") node ??= n.node;
      return !node;
    },
  });
  const found = node as SyntaxNode | null;
  const header = found?.getChild("TableHeader");
  const dashes = found?.getChild("TableDelimiter");
  if (!found || !header || !dashes) return null;
  const rows = [header, ...found.getChildren("TableRow")].map((row) => readRow(state.doc, row.from));
  const delimiter = readRow(state.doc, dashes.from);
  return { from: rows[0]!.from, to: Math.max(delimiter.to, rows.at(-1)!.to), rows, delimiter, columns: delimiter.cells.length };
}

/** How many cells row `row` is drawn with: missing ones, and any past the header's. */
export function widthOf(table: Table, row: number): number {
  return Math.max(table.columns, table.rows[row]?.cells.length ?? 0);
}

// ---------------------------------------------------------------------------------------
// A cell's Markdown as it is typed (a bar is `|`) and as it is written (`\|`)

export function shownText(written: string): string {
  return written.replace(/\\([\s\S])/g, (pair, next: string) => (next === "|" ? "|" : pair));
}

/** A bar typed after a backslash is escaped by it already, which is how it reads in Markdown. */
export function writtenText(shown: string): string {
  return shown.replace(/\\[\s\S]|\|/g, (part) => (part === "|" ? "\\|" : part));
}

const endsInEscape = (text: string) => /(?:^|[^\\])(?:\\\\)*\\$/.test(text);

/** Text that can start a line without being read as a list, a quote, a heading or no text. */
const startsPlainly = (text: string) => /^[\p{L}\p{N}]/u.test(text) && !/^\d+[.)]/.test(text);

/** The smallest change from `before` to `after`. It never parts the halves of one character. */
export function splice(before: string, after: string): Change | null {
  if (before === after) return null;
  const most = Math.min(before.length, after.length);
  let from = 0;
  while (from < most && before[from] === after[from]) from++;
  if (from > 0 && /[\uD800-\uDBFF]/.test(before[from - 1]!)) from--;
  let tail = 0;
  while (tail < most - from && before[before.length - 1 - tail] === after[after.length - 1 - tail]) tail++;
  if (tail > 0 && /[\uDC00-\uDFFF]/.test(before[before.length - tail]!)) tail--;
  return { from, to: before.length - tail, insert: after.slice(from, after.length - tail) };
}

/** `typed` was made from `base`, which is `now` by this time: both changes, one after the other. */
export function mergeText(base: string, typed: string, now: string): string {
  const mine = ChangeSet.of(splice(base, typed) ?? [], base.length);
  const theirs = ChangeSet.of(splice(base, now) ?? [], base.length);
  return mine.map(theirs).apply(Text.of([now])).toString();
}

// ---------------------------------------------------------------------------------------
// Writing one cell

/** The cell being edited. `from..to` is exactly what was typed, spaces at its ends included. */
export interface ActiveCell extends Span {
  col: number;
  /** The row ends before this column: `from` and `to` are where the row ends. */
  missing: boolean;
}

export function cellAt(table: Table, { row, col }: CellPlace): ActiveCell | null {
  const line = table.rows[row];
  const cell = line?.cells[col];
  if (cell) return { from: cell.from, to: cell.to, col, missing: false };
  return line && col >= 0 && col < table.columns ? { from: line.end, to: line.end, col, missing: true } : null;
}

export function placeOf(table: Table, cell: ActiveCell): CellPlace | null {
  const row = table.rows.findIndex((line) => line.from <= cell.from && cell.to <= line.to);
  return row < 0 ? null : { row, col: cell.col };
}

/** The change that makes `cell` hold `written`, and where the cell is after it. Bars are added
 *  only where the row would stop being the same row of the table without them. */
export function writeCell(doc: Text, table: Table, cell: ActiveCell, written: string): { change: Change; cell: ActiveCell } | null {
  const row = table.rows[placeOf(table, cell)?.row ?? -1];
  if (!row) return null;
  if (cell.missing) {
    if (!written) return null;
    const before = (row.closed ? "" : " |") + "  |".repeat(cell.col - row.cells.length) + " ";
    const from = row.end + before.length;
    return {
      change: { from: row.end, to: row.end, insert: `${before}${written} |` },
      cell: { from, to: from + written.length, col: cell.col, missing: false },
    };
  }
  const lead = !row.led && cell.col === 0 && !startsPlainly(written) ? "| " : "";
  // An empty cell with no bar after it does not count as a cell. That matters when it is the row's
  // only one, and in the header, which must have as many cells as the line of dashes.
  const last = cell.col === row.cells.length - 1 && !row.closed;
  // A backslash at the end must not take the bar after it.
  const after = !written.trim() && last && (cell.col === 0 || row === table.rows[0]) ? " |"
    : endsInEscape(written) && doc.sliceString(cell.to, cell.to + 1) === "|" ? " " : "";
  const change = splice(doc.sliceString(cell.from, cell.to), lead + written + after);
  if (!change) return null;
  const from = cell.from + lead.length;
  return {
    change: { from: cell.from + change.from, to: cell.from + change.to, insert: change.insert },
    cell: { from, to: from + written.length, col: cell.col, missing: false },
  };
}

// ---------------------------------------------------------------------------------------
// Rows and columns

/** Adds an empty row under row `after`; 0 is the header, whose line of dashes comes first. */
export function insertRow(table: Table, after: number): Change[] {
  const above = after === 0 ? table.delimiter : table.rows[after]!;
  return [{ from: above.to, to: above.to, insert: `\n${above.prefix}|${"  |".repeat(table.columns)}` }];
}

/** The last row, before a `^block-id` written right under the table, which reads as a row. */
export function lastRow(table: Table, state: EditorState): number {
  const last = table.rows.length - 1;
  const text = state.sliceDoc(table.rows[last]!.from, table.rows[last]!.to);
  return last > 0 && /^\^[A-Za-z0-9-]+\s*$/.test(text) ? last - 1 : last;
}

/** Removes a row of the body. The header stays: without it there is no table. */
export function deleteRow(table: Table, row: number): Change[] {
  const line = table.rows[row];
  return line && row > 0 ? [{ from: line.from - line.prefix.length - 1, to: line.to, insert: "" }] : [];
}

/** Adds an empty column before column `at`. A row that ends sooner is left as it is. */
export function insertColumn(table: Table, at: number): Change[] {
  return [...table.rows, table.delimiter].filter((row) => row.cells.length >= at).map((row) => {
    const empty = row === table.delimiter ? " --- " : "  ";
    const [from, insert] = at === 0
      ? row.led ? [row.from + 1, `${empty}|`] : [row.from, `|${empty}| `]
      : row.cells[at - 1]!.slot.to < row.to
        ? [row.cells[at - 1]!.slot.to, `|${empty}`]
        : [row.to, ` |${empty}|`];
    return { from, to: from, insert };
  });
}

/** Removes a column. The last one stays. */
export function deleteColumn(doc: Text, table: Table, col: number): Change[] {
  if (table.columns < 2 || col >= table.columns) return [];
  return [...table.rows, table.delimiter].flatMap((row) => {
    const cell = row.cells[col];
    if (!cell) return [];
    if (row.cells.length === 1) return writeCell(doc, table, { from: cell.from, to: cell.to, col, missing: false }, "")?.change ?? [];
    const barred = cell.slot.to < row.to;
    const change = { from: cell.slot.from, to: cell.slot.to + (barred ? 1 : 0), insert: col === 0 && !row.led ? "|" : "" };
    // The editor's parser knows a lone cell of dashes only by the bar after it.
    const alone = row === table.delimiter && row.cells.length === 2 && col === 0 && !row.closed;
    return alone ? [change, { from: row.to, to: row.to, insert: " |" }] : [change];
  });
}

// ---------------------------------------------------------------------------------------
// The cell being edited, followed through every change

export const setActiveCell = StateEffect.define<ActiveCell | null>();

/** Where the cell is after a change made elsewhere, or null when it is no longer there. */
function follow(cell: ActiveCell, tr: Transaction): ActiveCell | null {
  let changes = tr.changes;
  if (changes.touchesRange(cell.from, cell.to) === "cover") {
    // A reload replaces the whole text. What really changed may be somewhere else.
    changes = ChangeSet.of(splice(tr.startState.doc.toString(), tr.newDoc.toString()) ?? [], tr.startState.doc.length);
    if (changes.touchesRange(cell.from, cell.to) === "cover") return null;
  }
  const from = changes.mapPos(cell.from, cell.missing ? 1 : -1);
  const to = Math.max(from, changes.mapPos(cell.to, 1));
  const table = tableAt(tr.state, from);
  const at = table?.rows.findIndex((row) => row.from - row.prefix.length <= from && to <= row.to) ?? -1;
  if (!table || at < 0) return null;
  if (cell.missing) return cellAt(table, { row: at, col: cell.col });
  const row = table.rows[at]!;
  const col = row.cells.findIndex(({ slot }) => from <= slot.to && to >= slot.from);
  if (col >= 0) {
    const { slot } = row.cells[col]!;
    const start = Math.max(from, slot.from);
    return { from: start, to: Math.max(start, Math.min(to, slot.to)), col, missing: false };
  }
  // Emptied, and last in a row with no closing bar: what is left is the space after the last bar.
  return from >= row.end ? { from, to, col: row.cells.length, missing: false } : null;
}

export const activeCell = StateField.define<ActiveCell | null>({
  create: () => null,
  update(cell, tr) {
    for (const effect of tr.effects) if (effect.is(setActiveCell)) return effect.value;
    return cell && tr.docChanged ? follow(cell, tr) : cell;
  },
});
