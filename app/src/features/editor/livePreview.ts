// Live preview: the note is edited as formatted text. Markdown syntax (`#`, `**`, `[[ ]]`,
// link destinations, `> `, list marks) is hidden except where the cursor or selection is
// in, or right against, the element it belongs to: the bold word, the link, the heading.
// The rest of the line stays formatted.
//
// Only decorations: the document is never changed to draw the preview, so what is saved
// is exactly what was typed. The one exception is a click on a task checkbox, which is
// an ordinary edit (`[ ]` <-> `[x]`).

import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import type { EditorState, Extension, Range } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate, WidgetType } from "@codemirror/view";
import { tags as t } from "@lezer/highlight";
import type { MarkdownConfig } from "@lezer/markdown";
import type { SyntaxNode } from "@lezer/common";

// ---------------------------------------------------------------------------------------
// Obsidian syntax the Markdown parser does not know: [[wikilinks]], ![[embeds]], ==highlight==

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

// ---------------------------------------------------------------------------------------
// Widgets. Each has `text`, what it stands for, so tests can read the preview as text.

class CheckboxWidget extends WidgetType {
  constructor(readonly checked: boolean) { super(); }
  get text() { return this.checked ? "☑ " : "☐ "; }
  eq(other: CheckboxWidget) { return other.checked === this.checked; }
  toDOM(view: EditorView) {
    const box = document.createElement("input");
    box.type = "checkbox";
    box.className = "cm-lp-task";
    box.checked = this.checked;
    box.setAttribute("aria-label", this.checked ? "Done" : "Not done");
    box.addEventListener("mousedown", (e) => e.preventDefault()); // keep the cursor where it is
    box.addEventListener("click", (e) => {
      e.preventDefault();
      if (view.state.readOnly) return;
      const at = view.posAtDOM(box);
      const marker = view.state.sliceDoc(at, at + 3);
      if (!/^\[[ xX]\]$/.test(marker)) return;
      view.dispatch({ changes: { from: at + 1, to: at + 2, insert: marker[1] === " " ? "x" : " " } });
    });
    return box;
  }
  ignoreEvent() { return true; }
}

class TextWidget extends WidgetType {
  constructor(readonly text: string, readonly className: string) { super(); }
  eq(other: TextWidget) { return other.text === this.text && other.className === this.className; }
  toDOM() {
    const el = document.createElement("span");
    el.className = this.className;
    el.textContent = this.text;
    return el;
  }
}

const hide = Decoration.replace({});
const lineClass = (cls: string) => Decoration.line({ class: cls });
const markClass = (cls: string) => Decoration.mark({ class: cls });

// ---------------------------------------------------------------------------------------
// Building the decorations

export type Span = { readonly from: number; readonly to: number };

/** True when a selection range is inside or right against `from..to` (edges count, so
 *  a cursor just before `**` or just after `]]` shows the syntax). */
export function touches(selection: readonly Span[], from: number, to: number): boolean {
  return selection.some((r) => r.from <= to && r.to >= from);
}

/** Front matter: `---` on the first line, up to the next `---` or `...` line. */
export function frontmatterEnd(state: EditorState): number {
  const doc = state.doc;
  if (doc.lines < 2 || doc.line(1).text.trimEnd() !== "---") return 0;
  for (let n = 2; n <= doc.lines; n++) {
    const text = doc.line(n).text.trimEnd();
    if (text === "---" || text === "...") return doc.line(n).to;
  }
  return 0;
}

const CALLOUT = /^\[!([A-Za-z0-9_-]+)\][+-]?[ \t]*/;
const BLOCK_ID = /(?:^|\s)(\^[A-Za-z0-9-]+)\s*$/;

export function buildDecorations(
  state: EditorState,
  selection: readonly Span[] = state.selection.ranges,
  ranges: readonly Span[] = [{ from: 0, to: state.doc.length }],
  tree = syntaxTree(state),
): DecorationSet {
  const doc = state.doc;
  const out: Range<Decoration>[] = [];
  const lineOf = (pos: number) => doc.lineAt(pos).number;
  const isActive = (from: number, to: number) => touches(selection, from, to);
  const eachLine = (from: number, to: number, fn: (line: { from: number; to: number; number: number; text: string }) => void) => {
    for (let n = lineOf(from), last = lineOf(to); n <= last; n++) fn(doc.line(n));
  };
  const add = (from: number, to: number, deco: Decoration) => {
    if (to < from || (to === from && !deco.spec.widget)) return;
    // A plugin may not hide a line break; nothing here should, but never try.
    if ((deco === hide || deco.spec.widget) && doc.sliceString(from, to).includes("\n")) return;
    out.push(deco.range(from, to));
  };
  const addLine = (pos: number, cls: string) => out.push(lineClass(cls).range(doc.lineAt(pos).from));
  /** Hides a mark and the spaces after it (`# `, `> `, `- `). */
  const hideWithSpace = (from: number, to: number) => {
    let end = to;
    while (end < doc.lineAt(from).to && /[ \t]/.test(doc.sliceString(end, end + 1))) end++;
    add(from, end, hide);
  };
  const codeLines = new Set<number>();

  const fm = frontmatterEnd(state);
  if (fm > 0) eachLine(0, fm, (l) => addLine(l.from, "cm-lp-frontmatter"));

  for (const { from, to } of ranges) {
    tree.iterate({
      from,
      to,
      enter(ref) {
        const node = ref.node;
        const name = node.name;
        if (name === "Document") return;
        if (node.from < fm) return false; // the parser does not know front matter; leave it raw

        const heading = /^ATXHeading(\d)$/.exec(name) ?? /^SetextHeading(\d)$/.exec(name);
        if (heading) {
          addLine(node.from, `cm-lp-heading cm-lp-h${heading[1]}`);
          return;
        }

        switch (name) {
          case "HeaderMark": {
            const parent = node.parent!;
            if (!parent.name.startsWith("ATXHeading") || isActive(parent.from, parent.to)) return;
            if (node.from === parent.from) hideWithSpace(node.from, node.to);
            else add(Math.max(parent.from, node.from - 1), node.to, hide); // closing `##`
            return;
          }
          case "EmphasisMark":
          case "StrikethroughMark":
          case "HighlightMark":
          case "WikilinkMark": {
            const parent = node.parent!;
            if (!isActive(parent.from, parent.to)) add(node.from, node.to, hide);
            return;
          }
          case "CodeMark": {
            const parent = node.parent!;
            if (parent.name === "InlineCode" && !isActive(parent.from, parent.to)) add(node.from, node.to, hide);
            return;
          }
          case "Highlight":
            add(node.from, node.to, markClass("cm-lp-highlight"));
            return;
          case "Escape":
            if (!isActive(node.from, node.to)) add(node.from, node.from + 1, hide);
            return false;
          case "Link":
            link(node);
            return false;
          case "Wikilink":
            wikilink(node);
            return false;
          case "Embed":
          case "Image":
            add(node.from, node.to, markClass("cm-lp-embed"));
            return false;
          case "URL":
            if (node.parent?.name !== "Link" && node.parent?.name !== "Image") add(node.from, node.to, markClass("cm-lp-link"));
            return;
          case "Blockquote":
            blockquote(node);
            return;
          case "ListMark":
            listMark(node);
            return;
          case "TaskMarker": {
            // `- [ ] ` is one unit: the cursor anywhere on it shows all of it.
            const mark = node.parent?.parent?.getChild("ListMark");
            if (!isActive(mark ? mark.from : node.from, node.to)) {
              add(node.from, node.to, Decoration.replace({ widget: new CheckboxWidget(/x/i.test(doc.sliceString(node.from, node.to))) }));
              if (/x/i.test(doc.sliceString(node.from, node.to))) addLine(node.from, "cm-lp-task-done");
              hideWithSpace(node.to, node.to); // the space after `]`
            }
            return;
          }
          case "HorizontalRule":
            if (!isActive(node.from, node.to)) add(node.from, node.to, Decoration.replace({ widget: new TextWidget("", "cm-lp-hr") }));
            return false;
          case "FencedCode":
          case "CodeBlock":
            eachLine(node.from, node.to, (l) => {
              codeLines.add(l.number);
              addLine(l.from, "cm-lp-codeblock");
            });
            return false;
          case "Table":
            eachLine(node.from, node.to, (l) => addLine(l.from, "cm-lp-table"));
            return false;
          case "HTMLBlock":
          case "CommentBlock":
            eachLine(node.from, node.to, (l) => codeLines.add(l.number));
            return false;
        }
      },
    });
  }

  function link(node: SyntaxNode) {
    const marks = node.getChildren("LinkMark");
    if (marks.length < 2) return;
    const textFrom = marks[0].to;
    const textTo = marks[1].from;
    add(textFrom, textTo, markClass("cm-lp-link"));
    if (isActive(node.from, node.to)) return;
    add(marks[0].from, marks[0].to, hide);
    add(marks[1].from, node.to, hide); // `](destination "title")`
  }

  function wikilink(node: SyntaxNode) {
    const target = node.getChild("WikilinkTarget");
    const alias = node.getChild("WikilinkAlias");
    const label = alias ?? target;
    if (label) add(label.from, label.to, markClass("cm-lp-link"));
    if (isActive(node.from, node.to)) return;
    const marks = node.getChildren("WikilinkMark");
    if (alias && target) {
      add(marks[0].from, alias.from, hide); // `[[target|`
      add(alias.to, node.to, hide);
    } else {
      for (const m of marks) add(m.from, m.to, hide);
    }
  }

  function blockquote(node: SyntaxNode) {
    if (node.parent?.name === "Blockquote") return; // styled by the outermost quote
    const first = doc.lineAt(node.from);
    const afterMark = first.text.replace(/^\s*(>\s?)+/, "");
    const callout = CALLOUT.exec(afterMark);
    eachLine(node.from, node.to, (l) => {
      addLine(l.from, callout ? "cm-lp-callout" : "cm-lp-quote");
      const m = /^\s*(?:>[ \t]?)+/.exec(l.text);
      if (m && !isActive(l.from, l.from + m[0].length)) add(l.from, l.from + m[0].length, hide);
    });
    if (!callout) return;
    addLine(first.from, `cm-lp-callout-title cm-lp-callout-${callout[1].toLowerCase()}`);
    const start = first.from + (first.text.length - afterMark.length);
    if (isActive(start, start + callout[0].length)) return;
    const hasTitle = afterMark.slice(callout[0].length).trim().length > 0;
    const type = callout[1].charAt(0).toUpperCase() + callout[1].slice(1).toLowerCase();
    add(start, start + callout[0].length, hasTitle ? hide : Decoration.replace({ widget: new TextWidget(type, "cm-lp-callout-label") }));
  }

  function listMark(node: SyntaxNode) {
    const item = node.parent;
    if (!item) return;
    const task = item.getChild("Task");
    const marker = task?.getChild("TaskMarker");
    if (isActive(node.from, marker && task!.from <= doc.lineAt(node.from).to ? marker.to : node.to)) return;
    if (task && task.from <= doc.lineAt(node.from).to) {
      hideWithSpace(node.from, node.to);
    } else if (item.parent?.name === "BulletList") {
      add(node.from, node.to, Decoration.replace({ widget: new TextWidget("•", "cm-lp-bullet") }));
    }
  }

  // Block ids at the end of a paragraph line (`^id`) stay visible but quiet.
  for (const { from, to } of ranges) {
    eachLine(Math.max(from, fm), to, (l) => {
      if (codeLines.has(l.number) || (fm > 0 && l.from <= fm)) return;
      const m = BLOCK_ID.exec(l.text);
      if (m) {
        const at = l.from + l.text.lastIndexOf(m[1]);
        add(at, at + m[1].length, markClass("cm-lp-blockid"));
      }
    });
  }

  return Decoration.set(out, true);
}

/** The whole document, fully parsed; for tests and short notes. */
export function previewOf(state: EditorState, selection: readonly Span[] = state.selection.ranges): DecorationSet {
  const tree = ensureSyntaxTree(state, state.doc.length, 5000) ?? syntaxTree(state);
  return buildDecorations(state, selection, undefined, tree);
}

const livePreviewPlugin = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) {
      this.decorations = this.build(view);
    }
    update(u: ViewUpdate) {
      if (u.docChanged || u.selectionSet || u.viewportChanged || syntaxTree(u.startState) !== syntaxTree(u.state)) {
        this.decorations = this.build(u.view);
      }
    }
    build(view: EditorView) {
      return buildDecorations(view.state, view.state.selection.ranges, view.visibleRanges);
    }
  },
  { decorations: (v) => v.decorations },
);

export function livePreview(): Extension {
  return [livePreviewPlugin, EditorView.editorAttributes.of({ class: "cm-live-preview" })];
}
