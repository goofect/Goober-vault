import { completionKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, indentWithTab } from "@codemirror/commands";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { codeFolding, foldKeymap, syntaxHighlighting, syntaxTree } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Annotation, Compartment, EditorState, Transaction, type EditorSelection, type Extension } from "@codemirror/state";
import { drawSelection, EditorView, highlightSpecialChars, keymap } from "@codemirror/view";
import { tagHighlighter, tags as t } from "@lezer/highlight";
import { blockPreview } from "./blocks";
import { suggestions, type Suggestions } from "./completion";
import type { Sanitize } from "./sanitize";
import { type EmbedContent, type ImageSource, livePreview, previewHooks, revealingSelection, touches } from "./livePreview";
import { obsidianMarkdown } from "./markdownSyntax";
import type { SourceEdit } from "../../host/types";
import { fromSession } from "./session";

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
  onEdit(edits: SourceEdit[], selection: EditorSelection, userEvent?: string): void;
  undo(): boolean;
  redo(): boolean;
  onSave(): void;
  onBlur(): void;
  /** A `[[wikilink]]` target (with any `#heading` or `#^block`) or a Markdown link's
   *  destination, as written. */
  onFollowLink(target: string): void;
  /** A `#tag` was clicked (with the `#`). */
  onTag?(tag: string): void;
  /** Content for a `![[note]]` embed. */
  embed?(target: string): Promise<EmbedContent | null>;
  ancestorPaths?(): ReadonlySet<string>;
  mountMirror?(content: EmbedContent, container: HTMLElement, ancestors: ReadonlySet<string>): Promise<() => void> | (() => void);
  /** A URL for an image link, or why there is none. */
  image?(target: string): Promise<ImageSource>;
  /** Index data for link and tag suggestions while typing. */
  suggest?: Suggestions;
  /** The Rust HTML sanitiser; without it, note HTML shows as text. */
  sanitize?: Sanitize;
}

const WIKILINK = /!?\[\[([^\[\]|]+)(?:\|[^\[\]]*)?\]\]/g;
const MD_LINK = /!?\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)/g;

/** CodeMirror owns its component selectors; semantic values arrive through root tokens. */
const semanticEditorTheme = EditorView.theme({
  "&": {
    color: "var(--text-primary)",
    backgroundColor: "var(--editor-surface, var(--surface-base))",
  },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": {
    fontFamily: "var(--font-text)",
    overflow: "visible",
    lineHeight: "var(--line-height)",
  },
  ".cm-content": { padding: "0", caretColor: "var(--text-primary)" },
  ".cm-line": { paddingInline: "0" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--text-primary)" },
  ".cm-selectionBackground, &.cm-focused .cm-selectionBackground": {
    backgroundColor: "var(--selection)",
  },
  ".cm-content ::selection": { backgroundColor: "var(--selection)" },
  ".cm-selectionMatch, .cm-searchMatch": { backgroundColor: "var(--selection)" },
  ".cm-panels": {
    backgroundColor: "var(--surface-elevated)",
    color: "var(--text-primary)",
    borderColor: "var(--border-subtle)",
  },
  ".cm-panels-top": { borderBottom: "1px solid var(--border-subtle)" },
  ".cm-search": {
    display: "flex",
    flexWrap: "wrap",
    alignItems: "center",
    gap: "var(--space)",
    padding: "calc(2 * var(--space)) calc(6 * var(--space))",
    fontFamily: "var(--font-ui)",
    fontSize: "var(--text-size)",
  },
  ".cm-search input, .cm-search .cm-textfield": {
    padding: "0 calc(2 * var(--space))",
    backgroundColor: "var(--surface-base)",
    color: "var(--text-primary)",
    border: "1px solid var(--border-subtle)",
    fontFamily: "var(--font-ui)",
    fontSize: "var(--text-size)",
    height: "var(--row-height)",
  },
  ".cm-search .cm-button": {
    padding: "0 calc(2 * var(--space))",
    backgroundColor: "transparent",
    backgroundImage: "none",
    color: "var(--text-primary)",
    border: "1px solid var(--border-subtle)",
    fontFamily: "var(--font-ui)",
    fontSize: "var(--text-size)",
  },
  ".cm-search label": { color: "var(--text-secondary)" },
  ".cm-searchMatch-selected": { outline: "1px solid var(--accent)" },
  ".cm-tooltip-autocomplete": {
    padding: "var(--space)",
    backgroundColor: "var(--surface-elevated)",
    color: "var(--text-primary)",
    border: "1px solid var(--border-subtle)",
    borderRadius: "var(--radius)",
    fontFamily: "var(--font-ui)",
    fontSize: "var(--text-size)",
    boxShadow: "var(--shadow)",
  },
  ".cm-tooltip-autocomplete > ul > li": {
    paddingInline: "calc(2 * var(--space))",
    borderRadius: "var(--radius-small)",
    lineHeight: "var(--row-height)",
  },
  ".cm-tooltip-autocomplete > ul > li[aria-selected]": {
    backgroundColor: "var(--selection)",
    color: "var(--text-primary)",
  },
  ".cm-completionDetail": {
    marginInlineStart: "calc(3 * var(--space))",
    color: "var(--text-secondary)",
    fontStyle: "normal",
  },
  ".cm-completionMatchedText": { textDecoration: "none", fontWeight: "600" },
});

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
  if (!always && touches(revealingSelection(view.state), line.from + link.from, line.from + link.to)) return false;
  hooks.onFollowLink(link.target);
  return true;
}

/** Opens the `#tag` at `pos`, unless it is being edited (its text is under the cursor). */
function openTagAt(view: EditorView, pos: number, hooks: EditorHooks): boolean {
  if (!hooks.onTag) return false;
  for (let n: ReturnType<ReturnType<typeof syntaxTree>["resolveInner"]> | null = syntaxTree(view.state).resolveInner(pos, 1); n; n = n.parent) {
    if (n.name !== "Tag") continue;
    if (touches(revealingSelection(view.state), n.from, n.to)) return false;
    hooks.onTag(view.state.sliceDoc(n.from, n.to));
    return true;
  }
  return false;
}

/** Starts properties on a note that has none: an empty front matter block, cursor in it. */
function addProperties(view: EditorView): boolean {
  if (view.state.readOnly || view.state.doc.line(1).text.trimEnd() === "---") return false;
  const br = view.state.lineBreak;
  view.dispatch({ changes: { from: 0, insert: `---${br}${br}---${br}` }, selection: { anchor: 3 + br.length } });
  return true;
}

/** The note editor: live preview over plain Markdown (see livePreview.ts). */
export function noteEditorExtensions(hooks: EditorHooks): Extension[] {
  return [
    semanticEditorTheme,
    drawSelection(),
    highlightSpecialChars(),
    EditorView.lineWrapping,
    codeFolding(),
    // GFM base: tables, strikethrough, task lists. Enter continues lists (markdownKeymap).
    markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
    syntaxHighlighting(markdownClasses),
    previewHooks.of({
      followLink: (t) => hooks.onFollowLink(t),
      openTag: (t) => hooks.onTag?.(t),
      embed: hooks.embed,
      ancestorPaths: hooks.ancestorPaths,
      mountMirror: hooks.mountMirror,
      image: hooks.image,
      sanitize: hooks.sanitize,
    }),
    livePreview(),
    blockPreview(),
    hooks.suggest ? suggestions(hooks.suggest) : [],
    search({ top: true }),
    highlightSelectionMatches(),
    keymap.of([
      { key: "Mod-s", preventDefault: true, run: () => (hooks.onSave(), true) },
      { key: "Mod-z", run: () => hooks.undo() },
      { key: "Mod-Shift-z", run: () => hooks.redo() },
      { key: "Mod-y", run: () => hooks.redo() },
      { key: "Mod-Enter", run: (v) => followAt(v, v.state.selection.main.head, hooks, true) },
      { key: "Mod-;", run: addProperties },
      ...completionKeymap,
      ...searchKeymap,
      ...foldKeymap,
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
        if (!followAt(view, pos, hooks, isMac ? e.metaKey : e.ctrlKey) && !openTagAt(view, pos, hooks)) return false;
        e.preventDefault();
        return true;
      },
    }),
    EditorView.updateListener.of((u) => {
      for (const transaction of u.transactions) {
        if (!transaction.docChanged || transaction.annotation(fromDisk) || transaction.annotation(fromSession)) continue;
        const edits: SourceEdit[] = [];
        transaction.changes.iterChanges((from, to, _fromB, _toB, inserted) => {
          edits.push({ from, to, insert: inserted.toString() });
        });
        hooks.onEdit(edits, transaction.newSelection, transaction.annotation(Transaction.userEvent));
      }
      if (u.focusChanged && !u.view.hasFocus) hooks.onBlur();
    }),
  ];
}
