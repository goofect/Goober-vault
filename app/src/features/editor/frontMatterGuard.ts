// A note's properties are hidden as a block at its top (blocks.ts). What a person cannot
// see must not change under their hands, so while the block is hidden the cursor stays out
// of it and the person's edits leave it alone (REQ-EDT-15). "Edit YAML" and a search hit
// put the cursor in it, which shows it, and then it is ordinary text.

import { EditorSelection, EditorState, type Extension, type Text, type Transaction } from "@codemirror/state";
import { readFrontMatter } from "./properties";
import { fromDisk, fromSession } from "./session";

/** Where the hidden block ends and where the text after it starts, or null when there is
 *  no block or the selection shows it (the rule `isRevealed` in blocks.ts draws by). */
function hiddenBlock(doc: Text, selection: EditorSelection): { end: number; body: number } | null {
  const fm = readFrontMatter(doc);
  if (!fm) return null;
  const firstLineEnd = doc.line(1).to;
  if (selection.ranges.some((r) => r.to > firstLineEnd && r.from <= fm.insertAt)) return null;
  return { end: fm.end, body: Math.min(fm.end + 1, doc.length) };
}

/** The block hidden from the person making this change; what the disk or another view wrote
 *  is applied as it is. */
const hiddenBefore = (tr: Transaction) =>
  tr.annotation(fromSession) || tr.annotation(fromDisk) ? null : hiddenBlock(tr.startState.doc, tr.startState.selection);

export function frontMatterGuard(): Extension {
  return [
    EditorState.changeFilter.of((tr) => {
      const block = hiddenBefore(tr);
      return block ? [0, block.body] : true;
    }),
    EditorState.transactionFilter.of((tr) => {
      if (!tr.docChanged && !tr.selection) return tr;
      const before = hiddenBefore(tr);
      // Nothing follows the block, not even a line break: typed text needs a line of its own.
      if (before && tr.docChanged && before.end === tr.startState.doc.length) {
        return [{ changes: { from: before.end, insert: tr.startState.lineBreak } }, tr];
      }
      // A selection made by hand, such as select all, does not reach into the block.
      const byHand = tr.isUserEvent("select") && !tr.isUserEvent("select.search");
      const block = (byHand && !tr.docChanged && before) || hiddenBlock(tr.newDoc, tr.newSelection);
      if (!block || tr.newSelection.ranges.every((r) => r.from >= block.body)) return tr;
      const ranges = tr.newSelection.ranges.map((r) =>
        EditorSelection.range(Math.max(r.anchor, block.body), Math.max(r.head, block.body)));
      return [tr, { selection: EditorSelection.create(ranges, tr.newSelection.mainIndex), sequential: true }];
    }),
  ];
}
