import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { syntaxHighlighting } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Annotation, Compartment, EditorState, type Extension } from "@codemirror/state";
import { drawSelection, EditorView, highlightSpecialChars, keymap } from "@codemirror/view";
import { tagHighlighter, tags as t } from "@lezer/highlight";
import { activeLines, Highlight, livePreview, Wikilink } from "./livePreview";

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
  for (const re of [WIKILINK, MD_LINK]) {
    for (const m of line.matchAll(re)) {
      if (offset >= m.index && offset <= m.index + m[0].length) return m[1].trim();
    }
  }
  return null;
}

const isMac = typeof navigator !== "undefined" && /mac/i.test(navigator.platform);

/** Follows the link at `pos`, if there is one. */
function followAt(view: EditorView, pos: number, hooks: EditorHooks): boolean {
  const line = view.state.doc.lineAt(pos);
  const target = linkAt(line.text, pos - line.from);
  if (target === null) return false;
  hooks.onFollowLink(target);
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
      { key: "Mod-Enter", run: (v) => followAt(v, v.state.selection.main.head, hooks) },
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
    // A click on a link follows it where the link is shown formatted. On the line being
    // edited, where its syntax shows, a click places the cursor; Mod-click still follows.
    EditorView.domEventHandlers({
      mousedown(e, view) {
        if (e.button !== 0 || e.shiftKey || e.altKey) return false;
        const pos = view.posAtCoords(e);
        if (pos === null) return false;
        const mod = isMac ? e.metaKey : e.ctrlKey;
        if (!mod && activeLines(view.state).has(view.state.doc.lineAt(pos).number)) return false;
        if (!followAt(view, pos, hooks)) return false;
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
