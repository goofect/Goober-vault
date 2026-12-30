// How far in each line of text is drawn. Markdown gives the spaces before a paragraph's lines no
// meaning and leaves them in the file, where people use them to set text under an outline item.
// So they are drawn as wide as a list's, and wrapped lines keep the indent. Only what is drawn
// changes: no list is made of these lines, and the spaces stay as typed (REQ-EDT-22).

import { countColumn, type Range, type Text } from "@codemirror/state";
import { Decoration } from "@codemirror/view";
import type { SyntaxNode, Tree } from "@lezer/common";

/** Spaces at the start of a line, with the no-break ones that pasted text brings, but not a BOM. */
const LEAD = /^[^\S\n\ufeff]*/;
const TAB = 4;
const TEXT = new Set(["Paragraph", "Task", "FootnoteDefinition"]);

/** `ii. ` or `II) `: a numeral that Markdown does not read as a list marker. */
const ROMAN = /^\s*([ivxlcdm]+|[IVXLCDM]+)[.)](?:\s|$)/;
/** A heading or a numbered item (`2. `, `3.1) `) starts a new outline. */
const NEW_OUTLINE = /^\s*(?:#{1,6}|\d+(?:\.\d+)*[.)])\s/;
/** Up to this many spaces less is the same level, as in Markdown. */
const SAME_LEVEL = 3;
/** shortcut: lines of one outline read each way; raise it if numerals further apart must line up. */
const REACH = 500;
const DIGITS: Record<string, number> = { i: 1, v: 5, x: 10, l: 50, c: 100, d: 500, m: 1000 };

/** The indents of the lines that start in `ranges`, from `start` (the end of the front matter). */
export function textIndents(doc: Text, tree: Tree, ranges: readonly { from: number; to: number }[], start: number): Range<Decoration>[] {
  const out: Range<Decoration>[] = [];
  const aligned = new Map<number, number>();
  const indent = (at: number, lead: string, columns: number, cls: string) => {
    // With no spaces to widen, the line itself moves in.
    const style = `--lp-indent: ${columns}${lead || !columns ? "" : "; text-indent: 0"}`;
    out.push(Decoration.line({ class: cls, attributes: { style } }).range(at));
    if (lead) out.push(Decoration.mark({ class: "cm-lp-indent", attributes: { style } }).range(at, at + lead.length));
  };
  for (const { from, to } of ranges) {
    tree.iterate({
      from,
      to,
      enter({ name, from: nodeFrom, to: nodeTo, node }) {
        if (name === "Document") return;
        if (nodeFrom < start || name === "Blockquote") return false; // a quote has an inset of its own
        const marker = name === "ListMark";
        if (!marker && !TEXT.has(name)) return;
        const bullet = marker ? null : bulletAround(node);
        const underBullet = bullet && columnsOf(doc.lineAt(bullet.from).text) + 2;
        for (let line = doc.lineAt(nodeFrom); ; line = doc.line(line.number + 1)) {
          const lead = LEAD.exec(line.text)![0];
          // Text that starts after a marker is drawn by that marker's line.
          if (line.from >= from && line.from <= to && nodeFrom <= line.from + lead.length) {
            let columns = marker ? columnsOf(line.text) : (alignedNumeral(doc, line.number, aligned) ?? columnsOf(line.text));
            // `- ` is typed as two columns and drawn as wide as `1. `, so text under it moves along.
            if (underBullet && columns >= underBullet) columns++;
            if (marker || columns) indent(line.from, lead, columns, marker ? "cm-lp-list" : "cm-lp-indented");
          }
          if (marker || line.to >= nodeTo) return;
        }
      },
    });
  }
  return out;
}

function bulletAround(node: SyntaxNode): SyntaxNode | null {
  const item = node.parent;
  return item?.name === "ListItem" && item.parent?.name === "BulletList" ? item : null;
}

function columnsOf(text: string): number {
  return countColumn(LEAD.exec(text)![0], TAB);
}

/** The column of the roman numeral on line `number`, or undefined when it has none. One that is
 *  a few spaces short of the numeral before it (`i.`, then `ii.`) lines up with that one. One
 *  further in, or short by more than a level, stays where it is, so nesting shows. */
function alignedNumeral(doc: Text, number: number, aligned: Map<number, number>): number | undefined {
  if (aligned.has(number) || !ROMAN.test(doc.line(number).text)) return aligned.get(number);
  let first = number;
  while (first > 1 && number - first < REACH && !NEW_OUTLINE.test(doc.line(first - 1).text)) first--;
  /** The numerals above, nearest first. */
  const before: { upper: boolean; value: number; own: number; drawn: number }[] = [];
  for (let n = first; n <= Math.min(doc.lines, number + REACH); n++) {
    const text = doc.line(n).text;
    if (n > number && NEW_OUTLINE.test(text)) break;
    const numeral = ROMAN.exec(text)?.[1];
    if (!numeral) continue;
    const item = { upper: numeral === numeral.toUpperCase(), value: romanValue(numeral), own: columnsOf(text) };
    const previous = before.filter((other) => other.upper === item.upper && other.value === item.value - 1);
    const drawn = (
      previous.find((other) => other.own === item.own) ??
      previous.find((other) => other.drawn > item.own && other.drawn - item.own <= SAME_LEVEL)
    )?.drawn ?? item.own;
    before.unshift({ ...item, drawn });
    aligned.set(n, drawn);
  }
  return aligned.get(number);
}

function romanValue(numeral: string): number {
  const digits = [...numeral.toLowerCase()].map((letter) => DIGITS[letter]!);
  return digits.reduce((sum, digit, i) => sum + (digit < (digits[i + 1] ?? 0) ? -digit : digit), 0);
}
