import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { syntaxHighlighting } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Annotation, Compartment, EditorState, type Extension } from "@codemirror/state";
import { drawSelection, EditorView, highlightSpecialChars, keymap } from "@codemirror/view";
import { tagHighlighter, tags as t } from "@lezer/highlight";
import { Highlight, livePreview, touches, Wikilink } from "./livePreview";

/** Marks transactions that load text from disk, so they are not counted as edits. */
export const fromDisk = Annotation.define<boolean>();

export const readOnly = new Compartment();
/** The file's own line separator, so the text saved back has the same line endings. */
export const lineSeparator = new Compartment();

/** Markdown syntax as `tok-*` classes, so the look lives in CSS tokens, not inline colours. */
const markdownClasses = tagHighlighter([
  { tag: t.heading1, class: "tok-heading tok-h1" },
  { tag: t.heading2, class: "tok-heading tok-h2" },
  { tag: t.heading3, class: "tok-heading tok-h3" },
  { tag: [t.heading4, t.heading5, t.heading6], class: "tok-heading" },
  { tag: t.emphasis, class: "tok-emphasis" },
  { tag: t.strong, class: "tok-strong" },
  { tag: t.strikethrough, class: "tok-strikethrough" },
  { tag: t.link, class: "tok-link" },
  { tag: t.url, class: "tok-url" },
  { tag: t.monospace, class: "tok-code" },
  { tag: t.quote, class: "tok-quote" },
  { tag: t.list, class: "tok-list" },
  { tag: t.contentSeparator, class: "tok-rule" },
  // Syntax marks: `#`, `**`, `>`, list bullets, link brackets, fences.
  { tag: [t.processingInstruction, t.meta, t.labelName], class: "tok-mark" },
  { tag: t.comment, class: "tok-comment" },
]);

export interface EditorHooks {
  onEdit(): void;
  onSave(): void;
  onBlur(): void;
  /** A `[[wikilink]]` target (with any `#heading` or `#^block`) or a Markdown link's
   *  destination, as written. */
  onFollowLink(target: string): void;
}

const WIKILINK = /!?\[\[([^\[\]|]+)(?:\|[^\[\]]*)?\]\]/g;
const MD_LINK = /!?\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)/g;

/** The link whose source covers `offset` in one line of text, if any. */
export function linkAt(line: string, offset: number): string | null {
  return linkSpanAt(line, offset)?.target ?? null;
}

/** The link covering `offset`, with its start and end offsets in the line. */
function linkSpanAt(line: string, offset: number): { target: string; from: number; to: number } | null {
  for (const re of [WIKILINK, MD_LINK]) {
    for (const m of line.matchAll(re)) {
      const to = m.index + m[0].length;
      if (offset >= m.index && offset <= to) return { target: m[1].trim(), from: m.index, to };
    }
  }
  return null;
}

const isMac = typeof navigator !== "undefined" && /mac/i.test(navigator.platform);

/** Follows the link at `pos`, if there is one. Unless `always`, a link whose syntax is
 *  showing (the cursor is on it, so it is being edited) is left alone. */
function followAt(view: EditorView, pos: number, hooks: EditorHooks, always: boolean): boolean {
  const line = view.state.doc.lineAt(pos);
  const link = linkSpanAt(line.text, pos - line.from);
  if (!link) return false;
  if (!always && touches(view.state.selection.ranges, line.from + link.from, line.from + link.to)) return false;
  hooks.onFollowLink(link.target);
  return true;
}

/** The note editor: live preview over plain Markdown (see livePreview.ts). */
export function noteEditorExtensions(hooks: EditorHooks): Extension[] {
  return [
    history(),
    drawSelection(),
    highlightSpecialChars(),
    EditorView.lineWrapping,
    // GFM base: tables, strikethrough, task lists. Enter continues lists (markdownKeymap).
    markdown({ base: markdownLanguage, extensions: [Wikilink, Highlight] }),
    syntaxHighlighting(markdownClasses),
    livePreview(),
    search({ top: true }),
    highlightSelectionMatches(),
    keymap.of([
      { key: "Mod-s", preventDefault: true, run: () => (hooks.onSave(), true) },
      { key: "Mod-Enter", run: (v) => followAt(v, v.state.selection.main.head, hooks, true) },
      ...searchKeymap,
      ...historyKeymap,
      ...defaultKeymap,
      // Tab indents; Escape then Tab moves focus out (CodeMirror's tab-focus escape).
      indentWithTab,
    ]),
    readOnly.of(EditorState.readOnly.of(false)),
    lineSeparator.of(EditorState.lineSeparator.of("\n")),
    EditorView.contentAttributes.of({
      "aria-label": "Note source",
      spellcheck: "true",
      autocorrect: "off",
      autocapitalize: "off",
    }),
    // A click on a formatted link follows it. A link whose syntax is showing (the cursor
    // is on it) takes the click as a cursor move; Mod-click follows it anyway.
    EditorView.domEventHandlers({
      mousedown(e, view) {
        if (e.button !== 0 || e.shiftKey || e.altKey) return false;
        const pos = view.posAtCoords(e);
        if (pos === null) return false;
        if (!followAt(view, pos, hooks, isMac ? e.metaKey : e.ctrlKey)) return false;
        e.preventDefault();
        return true;
      },
    }),
    EditorView.updateListener.of((u) => {
      if (u.docChanged && !u.transactions.some((t) => t.annotation(fromDisk))) hooks.onEdit();
      if (u.focusChanged && !u.view.hasFocus) hooks.onBlur();
    }),
  ];
}
