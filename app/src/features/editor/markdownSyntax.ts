// Obsidian syntax that CommonMark/GFM does not have, taught to the Markdown parser:
// [[wikilinks]] and ![[embeds]], ==highlight==, #tags, %%comments%%, $math$ and $$math$$
// blocks, and [^footnote] references. The parser only names the syntax; how it is drawn
// is in livePreview.ts and blocks.ts.

import { tags as t } from "@lezer/highlight";
import type { MarkdownConfig } from "@lezer/markdown";

/** `[[target]]`, `[[target|alias]]`, `![[embed]]`. */
export const Wikilink: MarkdownConfig = {
  defineNodes: [
    { name: "Wikilink", style: { "Wikilink/...": t.link } },
    { name: "Embed", style: { "Embed/...": t.link } },
    { name: "WikilinkMark", style: t.processingInstruction },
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
        const children = [cx.elt("WikilinkMark", pos, open)];
        if (bar < 0) {
          children.push(cx.elt("WikilinkTarget", open, open + close));
        } else {
          children.push(
            cx.elt("WikilinkTarget", open, open + bar),
            cx.elt("WikilinkMark", open + bar, open + bar + 1),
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

/** `#tag` and `#nested/tag`: not after a word character, and not only digits. */
export const Tag: MarkdownConfig = {
  defineNodes: [{ name: "Tag", style: t.labelName }],
  parseInline: [
    {
      name: "Tag",
      parse(cx, next, pos) {
        if (next !== 35 /* # */) return -1;
        const before = cx.slice(pos - 1, pos);
        if (before && !/[\s([{,;]/.test(before)) return -1;
        const m = /^#([\p{L}\p{N}_/-]+)/u.exec(cx.slice(pos, cx.end));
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

/** `[^1]` footnote references. Definitions (`[^1]: …`) parse as link references. */
export const FootnoteRef: MarkdownConfig = {
  defineNodes: [
    { name: "FootnoteRef", style: { "FootnoteRef/...": t.link } },
    { name: "FootnoteMark", style: t.processingInstruction },
    { name: "FootnoteLabel" },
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

/** Everything above, for `markdown({ extensions })`. */
export const obsidianMarkdown: MarkdownConfig[] = [Wikilink, Highlight, Tag, Comment, InlineMath, MathBlock, FootnoteRef];
