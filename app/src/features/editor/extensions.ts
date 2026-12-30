import { completionKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, indentWithTab } from "@codemirror/commands";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { codeFolding, foldKeymap, syntaxHighlighting, syntaxTree } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState, Transaction, type EditorSelection, type Extension } from "@codemirror/state";
import { drawSelection, EditorView, highlightSpecialChars, keymap } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";
import { tagHighlighter, tags as t } from "@lezer/highlight";
import { blockPreview } from "./blocks";
import { toggleMark, toggleTaskLines } from "./formatting";
import { suggestions, type Suggestions } from "./completion";
import type { Sanitize } from "./sanitize";
import { type EmbedContent, type ImageSource, livePreview, type PreviewHooks, previewHooks, revealingSelection, touches } from "./livePreview";
import { obsidianMarkdown } from "./markdownSyntax";
import type { SourceEdit } from "../../host/types";
import { fromDisk, fromSession } from "./session";
import { frontMatterGuard } from "./frontMatterGuard";
import { linkSpanAt } from "./linkTarget";
import { linkHoverPreview } from "./linkHoverPreview";
import { indentListItems, listEnter, outdentListItems } from "./listKeys";
import { imageInsert, type ImageInsertHooks } from "./imageInsert";
export { linkAt } from "./linkTarget";
export { fromDisk };

export const readOnly = new Compartment();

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

/** Asks the app for the block context menu at a point; handled where the commands live. */
export interface BlockMenuRequest {
  x: number;
  y: number;
  view: EditorView;
}

export interface EditorHooks {
  onEdit(edits: SourceEdit[], selection: EditorSelection, userEvent?: string): void;
  undo(): boolean;
  redo(): boolean;
  onSave(): void;
  onBlur(): void;
  /** A `[[wikilink]]` target (with any `#heading` or `#^block`) or a Markdown link's
   *  destination, as written. */
  /** `inNewTab` when the click asked for the note to open beside this one. */
  onFollowLink(target: string, position?: number, inNewTab?: boolean): void;
  onInstantiate?(schemaId: string, created: () => void): void;
  /** A `#tag` was clicked (with the `#`). */
  onTag?(tag: string): void;
  /** Content for a `![[note]]` embed. */
  embed?(target: string): Promise<EmbedContent | null>;
  /** Enrichment line for a link's hover preview; see `PreviewHooks.badge`. */
  badge?(path: string): Promise<string | null>;
  ancestorPaths?(): ReadonlySet<string>;
  mountMirror?(content: EmbedContent, container: HTMLElement, ancestors: ReadonlySet<string>): Promise<() => void> | (() => void);
  /** A URL for an image link, or why there is none. */
  image?(target: string): Promise<ImageSource>;
  /** Index data for link and tag suggestions while typing. */
  suggest?: Suggestions;
  /** The Rust HTML sanitiser; without it, note HTML shows as text. */
  sanitize?: Sanitize;
  /** Saves pasted and dropped images; without it they are refused. */
  images?: ImageInsertHooks;
  taskStatuses?: PreviewHooks["taskStatuses"];
  missingLinks?: PreviewHooks["missingLinks"];
  /** Draws a fenced `view` block (REQ-VUE-11); see `PreviewHooks.viewBlock`. */
  viewBlock?(from: () => number, body: string, container: HTMLElement, changed: () => void): () => void;
  /** Draws a fenced `view` block read-only from a saved file; see `PreviewHooks`. */
  staticViewBlock?(path: string, line: number, body: string, container: HTMLElement): () => void;
}

/** CodeMirror owns its component selectors; semantic values arrive through root tokens. */
const semanticEditorTheme = EditorView.theme({
  "&": {
    // Both follow the note around it, so a look set on the note reaches its text.
    color: "inherit",
    backgroundColor: "var(--editor-surface, var(--surface-base))",
  },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": {
    fontFamily: "inherit",
    overflow: "visible",
    // A fixed length: a theme's --text-size or --font-text never moves a Live Preview line
    // (D23, D102). Themes cannot set the token; a person's own CSS can, for every state at once.
    lineHeight: "var(--editor-line-height)",
  },
  ".cm-content": { padding: "0", caretColor: "var(--text-primary)" },
  // CodeMirror draws a 1em image beside hidden syntax. In a fixed line box it can stand
  // above the line, so the line grew with some fonts and sizes (W2a probe, D102). Its
  // base theme is unlayered, so only a theme rule outranks it.
  ".cm-line .cm-widgetBuffer": { height: "0.7em", verticalAlign: "baseline" },
  // Set here, unlayered, because CodeMirror's own padding is: a class names its inset instead.
  ".cm-line": { paddingInline: "var(--line-inset, 0) 0" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--text-primary)" },
  // The long selector is CodeMirror's own for a focused editor: a shorter one loses to its pale lavender.
  ".cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground": {
    backgroundColor: "var(--text-selection)",
  },
  ".cm-content ::selection": { backgroundColor: "var(--text-selection)" },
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
    fontSize: "var(--ui-size)",
  },
  ".cm-search input, .cm-search .cm-textfield": {
    padding: "0 calc(2 * var(--space))",
    backgroundColor: "var(--surface-base)",
    color: "var(--text-primary)",
    border: "1px solid var(--border-subtle)",
    fontFamily: "var(--font-ui)",
    fontSize: "var(--ui-size)",
    height: "var(--row-height)",
  },
  ".cm-search .cm-button": {
    padding: "0 calc(2 * var(--space))",
    backgroundColor: "transparent",
    backgroundImage: "none",
    color: "var(--text-primary)",
    border: "1px solid var(--border-subtle)",
    fontFamily: "var(--font-ui)",
    fontSize: "var(--ui-size)",
  },
  ".cm-search label": { color: "var(--text-secondary)" },
  ".cm-searchMatch-selected": { outline: "1px solid var(--accent)" },
  ".cm-tooltip-autocomplete": {
    padding: "var(--space)",
    backgroundColor: "var(--surface-overlay)",
    color: "var(--text-primary)",
    border: "1px solid var(--border-subtle)",
    borderRadius: "var(--radius)",
    fontFamily: "var(--font-ui)",
    fontSize: "var(--ui-size)",
    boxShadow: "var(--shadow)",
  },
  // Named as exactly as CodeMirror's own rule, which gives the list a percentage height: WebKit
  // draws that as nothing here.
  ".cm-tooltip.cm-tooltip-autocomplete > ul": { height: "auto", fontFamily: "var(--font-ui)" },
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

const isMac = typeof navigator !== "undefined" && /mac/i.test(navigator.platform);
const MAX_BLOCK_DRAG_GHOST_CODE_POINTS = 120;
const blockDragGraphemeSegmenter = typeof Intl.Segmenter === "undefined"
  ? undefined
  : new Intl.Segmenter(undefined, { granularity: "grapheme" });

function blockDragGhostText(text: string): string {
  let preview = "";
  let count = 0;
  if (!blockDragGraphemeSegmenter) {
    for (const character of text) {
      if (count === MAX_BLOCK_DRAG_GHOST_CODE_POINTS) return `${preview}…`;
      preview += character;
      count += 1;
    }
    return preview;
  }

  for (const { segment } of blockDragGraphemeSegmenter.segment(text)) {
    let segmentCodePoints = 0;
    for (const _ of segment) {
      segmentCodePoints += 1;
      if (count + segmentCodePoints > MAX_BLOCK_DRAG_GHOST_CODE_POINTS) return `${preview}…`;
    }
    preview += segment;
    count += segmentCodePoints;
  }
  return preview;
}

function createBlockDragGhost(event: DragEvent, text: string): HTMLElement | undefined {
  const transfer = event.dataTransfer;
  if (!transfer || text.length === 0) return;
  const ghost = document.createElement("div");
  ghost.className = "editor-block-drag-ghost";
  ghost.setAttribute("aria-hidden", "true");
  ghost.textContent = blockDragGhostText(text);
  document.body.append(ghost);
  try {
    transfer.setDragImage(ghost, 8, 8);
  } catch {
    ghost.remove();
    return;
  }
  return ghost;
}

/** Follows the link at `pos`, if there is one. Unless `always`, a link whose syntax is
 *  showing (the cursor is on it, so it is being edited) is left alone. */
function followAt(view: EditorView, pos: number, hooks: EditorHooks, always: boolean, inNewTab = false): boolean {
  const line = view.state.doc.lineAt(pos);
  const link = linkSpanAt(line.text, pos - line.from);
  if (!link) return false;
  if (!always && touches(revealingSelection(view.state), line.from + link.from, line.from + link.to)) return false;
  hooks.onFollowLink(link.target, line.from + link.targetFrom, inNewTab);
  return true;
}

function instantiateAt(view: EditorView, hooks: EditorHooks): boolean {
  if (!hooks.onInstantiate || view.state.readOnly || !view.state.selection.main.empty) return false;
  const selection = view.state.selection.main;
  const line = view.state.doc.lineAt(selection.head);
  if (selection.head !== line.to) return false;
  const command = /^\/instantiate\s+(.+?)\s*$/u.exec(line.text);
  const schemaId = command?.[1]?.trim();
  if (!schemaId) return false;
  for (let node: SyntaxNode | null = syntaxTree(view.state).resolveInner(line.from, 1); node; node = node.parent) {
    if (node.name === "FencedCode" || node.name === "CodeBlock") return false;
  }
  const original = line.text;
  const { from, to, number } = line;
  hooks.onInstantiate(schemaId, () => {
    if (view.state.sliceDoc(from, to) !== original) return;
    const removeTo = number < view.state.doc.lines ? Math.min(view.state.doc.length, to + 1) : to;
    view.dispatch({ changes: { from, to: removeTo, insert: "" }, selection: { anchor: from } });
  });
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

/** Whether a point is on a line's own text, not beside, below or between lines. */
function onText(view: EditorView, pos: number, x: number, y: number): boolean {
  const line = view.state.doc.lineAt(pos);
  if (!line.length) return false;
  const start = view.coordsAtPos(line.from);
  const end = view.coordsAtPos(line.to);
  return !!start && !!end && x >= start.left && y >= start.top && y <= end.bottom && (y < end.top || x <= end.right);
}

/** The note editor: live preview over plain Markdown (see livePreview.ts). */
export function noteEditorExtensions(hooks: EditorHooks): Extension[] {
  let blockDragGhost: HTMLElement | undefined;
  const clearBlockDragGhost = () => {
    blockDragGhost?.remove();
    blockDragGhost = undefined;
    document.removeEventListener("dragend", clearBlockDragGhost);
  };

  return [
    semanticEditorTheme,
    drawSelection(),
    highlightSpecialChars(),
    EditorView.lineWrapping,
    codeFolding(),
    listEnter, // before markdown(), whose own Enter would come first
    // GFM base: tables, strikethrough, task lists. Enter continues lists (markdownKeymap).
    markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
    syntaxHighlighting(markdownClasses),
    previewHooks.of({
      followLink: (t, position) => hooks.onFollowLink(t, position),
      openTag: hooks.onTag && ((t) => hooks.onTag?.(t)),
      embed: hooks.embed,
      badge: hooks.badge,
      ancestorPaths: hooks.ancestorPaths,
      mountMirror: hooks.mountMirror,
      image: hooks.image,
      sanitize: hooks.sanitize,
      taskStatuses: hooks.taskStatuses,
      missingLinks: hooks.missingLinks,
      viewBlock: hooks.viewBlock,
      staticViewBlock: hooks.staticViewBlock,
    }),
    livePreview(),
    linkHoverPreview,
    imageInsert(hooks.images),
    blockPreview(),
    frontMatterGuard(),
    hooks.suggest ? suggestions(hooks.suggest) : [],
    search({ top: true }),
    highlightSelectionMatches(),
    keymap.of([
      { key: "Enter", run: (view) => instantiateAt(view, hooks) },
      { key: "Mod-s", preventDefault: true, run: () => (hooks.onSave(), true) },
      { key: "Mod-z", run: () => hooks.undo() },
      { key: "Mod-Shift-z", run: () => hooks.redo() },
      { key: "Mod-y", run: () => hooks.redo() },
      { key: "Mod-Enter", run: (v) => followAt(v, v.state.selection.main.head, hooks, true) },
      { key: "Mod-;", run: addProperties },
      { key: "Mod-b", run: toggleMark("**") },
      { key: "Mod-i", run: toggleMark("*") },
      { key: "Mod-l", run: toggleTaskLines },
      ...completionKeymap,
      ...searchKeymap,
      ...foldKeymap,
      ...defaultKeymap,
      { key: "Tab", run: indentListItems, shift: outdentListItems },
      // Tab indents; Escape then Tab moves focus out (CodeMirror's tab-focus escape).
      indentWithTab,
    ]),
    readOnly.of(EditorState.readOnly.of(false)),
    EditorView.contentAttributes.of({
      "aria-label": "Note source",
      spellcheck: "true",
      autocorrect: "off",
      autocapitalize: "off",
    }),
    // A click on a formatted link follows it. A link whose syntax is showing (the cursor
    // is on it) takes the click as a cursor move; Mod-click follows it anyway.
    EditorView.domEventHandlers({
      dragstart(event, view) {
        clearBlockDragGhost();
        const selection = view.state.selection.main;
        if (!selection.empty) {
          blockDragGhost = createBlockDragGhost(event, view.state.sliceDoc(selection.from, selection.to));
          if (blockDragGhost) document.addEventListener("dragend", clearBlockDragGhost, { once: true });
        }
        return false;
      },
      dragend() {
        clearBlockDragGhost();
        return false;
      },
      // A right click (or the keyboard's context-menu key) on the pane's own text asks for the
      // block menu. The text selection is kept when the click lands inside it, and a selection
      // elsewhere gives way to the clicked block. Embedded views are not note panes.
      contextmenu(e, view) {
        if (!view.dom.parentElement?.classList.contains("editor-surface") || view.state.readOnly) return false;
        const keyboard = e.button === 0 && e.clientX === 0 && e.clientY === 0;
        const pos = keyboard ? view.state.selection.main.head : view.posAtCoords(e);
        if (pos === null) return false;
        const { from, to } = view.state.selection.main;
        if (from !== to && pos >= from && pos <= to) return false;
        // On the text itself the system's menu stays (cut, copy, paste, spelling).
        if (!keyboard && onText(view, pos, e.clientX, e.clientY)) return false;
        const at = keyboard ? view.coordsAtPos(pos) : { left: e.clientX, bottom: e.clientY };
        if (!at) return false;
        if (!keyboard) view.dispatch({ selection: { anchor: pos } });
        e.preventDefault();
        view.dom.dispatchEvent(new CustomEvent<BlockMenuRequest>("editor:block-menu", {
          bubbles: true,
          detail: { x: at.left, y: at.bottom, view },
        }));
        return true;
      },
      mousedown(e, view) {
        if ((e.button !== 0 && e.button !== 1) || e.shiftKey || e.altKey) return false;
        // Past the end of a line, or below the text, the nearest position may end a link
        // the pointer is nowhere near: only a click on the text itself follows.
        const on = e.target instanceof Element ? e.target : null;
        if (on?.matches(".cm-line, .cm-content, .cm-scroller")) return false;
        const pos = view.posAtCoords(e);
        if (pos === null) return false;
        // Ctrl or Cmd with the click, or the middle button, opens the link in a new tab.
        const mod = isMac ? e.metaKey : e.ctrlKey;
        const inNewTab = mod || e.button === 1;
        if (!followAt(view, pos, hooks, mod, inNewTab) && (e.button !== 0 || !openTagAt(view, pos, hooks))) return false;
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
