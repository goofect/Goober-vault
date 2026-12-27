// Obsidian syntax that CommonMark/GFM does not have, taught to the Markdown parser:
// [[wikilinks]] and ![[embeds]], ==highlight==, #tags, %%comments%%, $math$ and $$math$$
// blocks, [^footnote] references and ^block-ids. The facts each must yield are in
// spec/obsidian-syntax.json, shared with the core (comrak). The parser only names the syntax; how it is drawn
// is in livePreview.ts and blocks.ts.

import { tags as t } from "@lezer/highlight";
import type { MarkdownConfig } from "@lezer/markdown";
import { splitRelation } from "./typedLink";

/** `[[target]]`, `[[target|alias]]`, `![[embed]]`. */
export const Wikilink: MarkdownConfig = {
  defineNodes: [
    { name: "Wikilink", style: { "Wikilink/...": t.link } },
    { name: "Embed", style: { "Embed/...": t.link } },
    { name: "WikilinkMark", style: t.processingInstruction },
    { name: "WikilinkRelation", style: t.processingInstruction },
    { name: "WikilinkTarget" },
    { name: "WikilinkAlias" },
  ],
  parseInline: [
    {
      name: "Wikilink",
      before: "Link",
      parse(cx, next, pos) {
        const embed = next === 33 /* ! */ && cx.char(pos + 1) === 91 && cx.char(pos + 2) === 91;
        if (!embed && !(next === 91 /* [ */ && cx.char(pos + 1) === 91)) return -1;
        const open = pos + (embed ? 3 : 2);
        const close = cx.slice(open, cx.end).indexOf("]]");
        if (close <= 0) return -1;
        const inner = cx.slice(open, open + close);
        if (/[[\]\n]/.test(inner)) return -1;
        const end = open + close + 2;
        const bar = inner.indexOf("|");
        // In a table cell the bar is written `\|`, and the backslash goes with the mark.
        const stop = bar > 0 && inner[bar - 1] === "\\" ? bar - 1 : bar;
        const children = [cx.elt("WikilinkMark", pos, open)];
        // `name:: ` states a relation and is not part of what the link names.
        const named = open + splitRelation(inner).prefix;
        if (named > open) children.push(cx.elt("WikilinkRelation", open, named));
        if (bar < 0) {
          children.push(cx.elt("WikilinkTarget", named, open + close));
        } else {
          children.push(
            cx.elt("WikilinkTarget", named, open + stop),
            cx.elt("WikilinkMark", open + stop, open + bar + 1),
            cx.elt("WikilinkAlias", open + bar + 1, open + close),
          );
        }
        children.push(cx.elt("WikilinkMark", open + close, end));
        return cx.addElement(cx.elt(embed ? "Embed" : "Wikilink", pos, end, children));
      },
    },
  ],
};

const HighlightDelim = { resolve: "Highlight", mark: "HighlightMark" };

/** `==highlighted==`, delimited like GFM strikethrough. */
export const Highlight: MarkdownConfig = {
  defineNodes: [{ name: "Highlight" }, { name: "HighlightMark", style: t.processingInstruction }],
  parseInline: [
    {
      name: "Highlight",
      after: "Emphasis",
      parse(cx, next, pos) {
        if (next !== 61 /* = */ || cx.char(pos + 1) !== 61 || cx.char(pos + 2) === 61) return -1;
        const before = cx.slice(pos - 1, pos);
        const after = cx.slice(pos + 2, pos + 3);
        return cx.addDelimiter(HighlightDelim, pos, pos + 2, !/\s|^$/.test(after), !/\s|^$/.test(before));
      },
    },
  ],
};

/** `#tag` and `#nested/tag`: at the start, after a space or after one of these (brackets,
 *  separators, formatting delimiters, the end of an HTML tag); made of letters, digits,
 *  `_`, `/` and `-`; not only digits. Same rule as the core's `scan_tags`. */
const TAG_AFTER = /[\s([{,;*_=~>"'!]/;
const TAG_NAME = /^#([\p{Alphabetic}\p{N}_/-]+)/u;

export const Tag: MarkdownConfig = {
  defineNodes: [{ name: "Tag", style: t.labelName }],
  parseInline: [
    {
      name: "Tag",
      parse(cx, next, pos) {
        if (next !== 35 /* # */) return -1;
        const before = cx.slice(pos - 1, pos);
        if (before && !TAG_AFTER.test(before)) return -1;
        const m = TAG_NAME.exec(cx.slice(pos, cx.end));
        if (!m || /^\d+$/.test(m[1])) return -1;
        return cx.addElement(cx.elt("Tag", pos, pos + m[0].length));
      },
    },
  ],
};

/** `%%comment%%` within a paragraph. */
export const Comment: MarkdownConfig = {
  defineNodes: [{ name: "PercentComment", style: { "PercentComment/...": t.comment } }, { name: "CommentMark", style: t.comment }],
  parseInline: [
    {
      name: "PercentComment",
      before: "Emphasis",
      parse(cx, next, pos) {
        if (next !== 37 /* % */ || cx.char(pos + 1) !== 37) return -1;
        const close = cx.slice(pos + 2, cx.end).indexOf("%%");
        if (close < 0) return -1;
        const end = pos + 2 + close + 2;
        return cx.addElement(
          cx.elt("PercentComment", pos, end, [cx.elt("CommentMark", pos, pos + 2), cx.elt("CommentMark", end - 2, end)]),
        );
      },
    },
  ],
};

/** `$inline math$`: no space just inside the dollars, and no digit right after the
 *  closing one, so "$5 and $10" stays text. `$$…$$` blocks are block syntax. */
export const InlineMath: MarkdownConfig = {
  defineNodes: [{ name: "InlineMath", style: t.special(t.content) }, { name: "MathMark", style: t.processingInstruction }],
  parseInline: [
    {
      name: "InlineMath",
      before: "Emphasis",
      parse(cx, next, pos) {
        if (next !== 36 /* $ */ || cx.char(pos + 1) === 36) return -1;
        const m = /^\$((?:\\.|[^\\$\n])*?[^\s\\$])\$(?!\d)/.exec(cx.slice(pos, cx.end));
        if (!m || /^\s/.test(m[1])) return -1;
        const end = pos + m[0].length;
        return cx.addElement(
          cx.elt("InlineMath", pos, end, [cx.elt("MathMark", pos, pos + 1), cx.elt("MathMark", end - 1, end)]),
        );
      },
    },
  ],
};

const MATH_FENCE = /^\s*\$\$/;

/** `$$` … `$$` on lines of their own, or `$$…$$` on one line. */
export const MathBlock: MarkdownConfig = {
  defineNodes: [{ name: "MathBlock", block: true, style: t.special(t.content) }],
  parseBlock: [
    {
      name: "MathBlock",
      before: "FencedCode",
      parse(cx, line) {
        const first = line.text.slice(line.pos);
        if (!MATH_FENCE.test(first)) return false;
        const start = cx.lineStart + line.pos;
        const rest = first.trimEnd().replace(MATH_FENCE, "");
        if (rest.length >= 2 && rest.endsWith("$$")) {
          const end = cx.lineStart + line.text.trimEnd().length;
          cx.nextLine();
          cx.addElement(cx.elt("MathBlock", start, end));
          return true;
        }
        while (cx.nextLine()) {
          if (line.text.trimEnd().endsWith("$$")) {
            const end = cx.lineStart + line.text.trimEnd().length;
            cx.nextLine();
            cx.addElement(cx.elt("MathBlock", start, end));
            return true;
          }
        }
        cx.addElement(cx.elt("MathBlock", start, cx.prevLineEnd()));
        return true;
      },
      endLeaf: (_cx, line) => MATH_FENCE.test(line.text.slice(line.pos)),
    },
  ],
};

const FOOTNOTE_DEF = /^\[\^([^\]\s]+)\]:[ \t]?/;

/** `[^1]` footnote references, and `[^1]: …` definitions with their text parsed inline
 *  (not as a link reference, which would hide links and tags inside it). A definition
 *  runs until a blank line or the next definition. */
export const FootnoteRef: MarkdownConfig = {
  defineNodes: [
    { name: "FootnoteRef", style: { "FootnoteRef/...": t.link } },
    { name: "FootnoteMark", style: t.processingInstruction },
    { name: "FootnoteLabel" },
    { name: "FootnoteDefinition", block: true },
  ],
  parseBlock: [
    {
      name: "FootnoteDefinition",
      before: "LinkReference",
      parse(cx, line) {
        if (line.indent >= 4) return false;
        const m = FOOTNOTE_DEF.exec(line.text.slice(line.pos));
        if (!m) return false;
        const start = cx.lineStart + line.pos;
        const label = [
          cx.elt("FootnoteMark", start, start + 2),
          cx.elt("FootnoteLabel", start + 2, start + 2 + m[1].length),
          cx.elt("FootnoteMark", start + 2 + m[1].length, start + m[0].length),
        ];
        let text = line.text.slice(line.pos + m[0].length);
        const textStart = start + m[0].length;
        let end = cx.lineStart + line.text.length;
        while (cx.nextLine()) {
          if (/^\s*$/.test(line.text) || FOOTNOTE_DEF.test(line.text.slice(line.pos))) break;
          text += "\n" + line.text;
          end = cx.lineStart + line.text.length;
        }
        const inline = cx.parser.parseInline(text, textStart);
        cx.addElement(cx.elt("FootnoteDefinition", start, end, [...label, ...inline]));
        return true;
      },
      endLeaf: (_cx, line) => line.indent < 4 && FOOTNOTE_DEF.test(line.text.slice(line.pos)),
    },
  ],
  parseInline: [
    {
      name: "FootnoteRef",
      before: "Link",
      parse(cx, next, pos) {
        if (next !== 91 /* [ */ || cx.char(pos + 1) !== 94 /* ^ */) return -1;
        const m = /^\[\^([^\]\s]+)\]/.exec(cx.slice(pos, cx.end));
        if (!m || cx.char(pos + m[0].length) === 58 /* : a definition */) return -1;
        const end = pos + m[0].length;
        return cx.addElement(
          cx.elt("FootnoteRef", pos, end, [
            cx.elt("FootnoteMark", pos, pos + 2),
            cx.elt("FootnoteLabel", pos + 2, end - 1),
            cx.elt("FootnoteMark", end - 1, end),
          ]),
        );
      },
    },
  ],
};

/** `^block-id`: after a space (or alone in its paragraph) and at the very end of the block,
 *  as in Obsidian and comrak. "Line ^x" followed by more lines of the paragraph is text. */
export const BlockId: MarkdownConfig = {
  defineNodes: [{ name: "BlockId", style: t.labelName }],
  parseInline: [
    {
      name: "BlockId",
      before: "Link",
      parse(cx, next, pos) {
        if (next !== 94 /* ^ */) return -1;
        const before = cx.slice(pos - 1, pos);
        if (before && !/\s/.test(before)) return -1;
        const m = /^\^([A-Za-z0-9-]+)\s*$/.exec(cx.slice(pos, cx.end));
        if (!m) return -1;
        return cx.addElement(cx.elt("BlockId", pos, pos + 1 + m[1].length));
      },
    },
  ],
};

/** A task with any status character (`- [/] …`), as the core's relaxed matching reads it;
 *  the GFM parser alone knows only space, `x` and `X`. */
export const TaskStatus: MarkdownConfig = {
  parseBlock: [
    {
      name: "TaskStatus",
      after: "SetextHeading",
      before: "TaskList",
      leaf(cx, leaf) {
        const m = /^(\[[^\n]\])[ \t]/u.exec(leaf.content);
        if (!m || cx.parentType().name !== "ListItem") return null;
        const end = m[1].length;
        return {
          nextLine: () => false,
          finish(cx, leaf) {
            cx.addLeafElement(leaf, cx.elt("Task", leaf.start, leaf.start + leaf.content.length, [
              cx.elt("TaskMarker", leaf.start, leaf.start + end),
              ...cx.parser.parseInline(leaf.content.slice(end), leaf.start + end),
            ]));
            return true;
          },
        };
      },
    },
  ],
};

/** Everything above, for `markdown({ extensions })`. */
export const obsidianMarkdown: MarkdownConfig[] = [Wikilink, Highlight, Tag, Comment, InlineMath, MathBlock, FootnoteRef, BlockId, TaskStatus];
