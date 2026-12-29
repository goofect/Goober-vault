// Live preview: the note is edited as formatted text. Markdown syntax (`#`, `**`, `[[ ]]`,
// link destinations, `> `, list marks) is hidden except on lines touched by a selection.
// Line styling stays put as the selection moves. While the editor does not have focus,
// nothing is revealed: the note reads fully formatted.
//
// Only decorations: the document is never changed to draw the preview, so what is saved
// is exactly what was typed. Exceptions are things a person clicks on purpose: a task
// checkbox (`[ ]` <-> `[x]`) and the properties panel (blocks.ts).
//
// This file draws inline syntax and per-line styling. Blocks that replace whole lines
// (properties, tables, math blocks) are in blocks.ts.

import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { type EditorState, type Extension, Facet, type Range, StateEffect, StateField, Transaction } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate, WidgetType } from "@codemirror/view";
import type { SyntaxNode, Tree } from "@lezer/common";
import type { TaskStatusDefinition } from "../../host/types";
import { VIEW_BLOCK_SCOPE_ID } from "../theme/scope";
import { renderMath } from "./math";
import { readFrontMatter } from "./properties";
import { cleaned, openingAttributes, requestClean, type Sanitize } from "./sanitize";
import { splitRelation } from "./typedLink";

// ---------------------------------------------------------------------------------------
// What the preview needs from the app

/** A note embedded with `![[…]]`: its sanitised HTML (from the host's renderer), or
 *  null `html` when the target is an attachment, not a note. */
export interface EmbedContent {
  path: string;
  html: string | null;
  /** 1-based line of the `#heading` or `#^block` named, if any. */
  line: number | null;
  blockId?: string | null;
  /** Core's current block ordinal for resolving an unanchored canonical block in LiveParse. */
  ordinal?: number | null;
  anchor?: string | null;
  headingPath?: string | null;
  ambiguous?: boolean;
  fragmentMissing?: boolean;
}

export interface PreviewHooks {
  followLink?(target: string, position?: number): void;
  openTag?(tag: string): void;
  embed?(target: string): Promise<EmbedContent | null>;
  /** A short line of enrichment for the note at `path` (status, redirect, extra labels), or
   *  null when it has none. Shown under a link's hover preview. */
  badge?(path: string): Promise<string | null>;
  /** The embed chain above this view: a path per whole note, `embedKey` per block or
   *  section (REQ-EDT-12). Every sibling embed receives a fresh Set. */
  ancestorPaths?(): ReadonlySet<string>;
  /** Mount an editable mirror while its widget is near the viewport. */
  mountMirror?(content: EmbedContent, container: HTMLElement, ancestors: ReadonlySet<string>): Promise<() => void> | (() => void);
  /** A URL the window can show for an image link, or why there is none. */
  image?(target: string): Promise<ImageSource>;
  /** The Rust HTML sanitiser: note HTML is drawn only once it has been through it. */
  sanitize?: Sanitize;
  /** The vault's task status map (D15); the core's fallback until it is known. */
  taskStatuses?(): readonly TaskStatusDefinition[] | undefined;
  /** The written targets of the note's links that name no file, as last indexed. */
  missingLinks?(): ReadonlySet<string>;
  /** A property's type from the vault's Obsidian settings (`multitext`, `date`…). */
  /** Draws a fenced `view` block (REQ-VUE-11) into `container`; `from` follows its widget as edits
   *  map it. `changed` asks the editor to measure again. Returns a disposer. */
  viewBlock?(from: () => number, body: string, container: HTMLElement, changed: () => void): () => void;
  /** Draws a fenced `view` block read-only from the saved file of `path`, by the source
   *  line where its fence opens (REQ-VUE-12). Returns a disposer. */
  staticViewBlock?(path: string, line: number, body: string, container: HTMLElement): () => void;
}

/** What an embed shows, so a block of an ancestor note is not mistaken for that note. */
function embedKey({ path, anchor, blockId, headingPath }: EmbedContent): string {
  const block = anchor ?? blockId;
  const fragment = block ? `#^${block}` : headingPath ? `#${headingPath}` : "";
  return path + fragment.toLowerCase();
}

/** Replaces each `view` code block in rendered note HTML with a static view block (D99).
 *  The rendered `<pre>` carries the fence's source line in `data-sourcepos`. */
export function drawStaticViewBlocks(
  root: HTMLElement,
  path: string,
  draw: NonNullable<PreviewHooks["staticViewBlock"]>,
): () => void {
  const disposers: (() => void)[] = [];
  for (const code of [...root.querySelectorAll<HTMLElement>("pre > code.language-view")]) {
    const pre = code.parentElement!;
    const line = parseInt(pre.getAttribute("data-sourcepos") ?? "", 10);
    if (!Number.isFinite(line)) continue;
    const box = document.createElement("div");
    box.className = "cm-lp-view-block cm-lp-view-block-static";
    box.dataset.scopeId = VIEW_BLOCK_SCOPE_ID;
    const content = document.createElement("div");
    content.className = "cm-lp-view-block-content";
    box.append(content);
    pre.replaceWith(box);
    disposers.push(draw(path, line, code.textContent ?? "", content));
  }
  return () => disposers.splice(0).forEach((dispose) => dispose());
}

export type ImageSource = { url: string } | { problem: string };

export const previewHooks = Facet.define<PreviewHooks, PreviewHooks>({ combine: (v) => v[0] ?? {} });

// ---------------------------------------------------------------------------------------
// Where syntax is revealed

export type Span = { readonly from: number; readonly to: number };

const setFocused = StateEffect.define<boolean>();

/** Whether the editor has focus. Without focus no syntax is revealed. */
export const focusedField = StateField.define<boolean>({
  create: () => false,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setFocused)) value = e.value;
    return value;
  },
});

const focusTracking: Extension = [focusedField, EditorView.focusChangeEffect.of((_state, focusing) => setFocused.of(focusing))];

const setComposing = StateEffect.define<boolean>();

/** State-backed IME guard shared by the block field and inline plugin. */
export const composingField = StateField.define<boolean>({
  create: () => false,
  update(value, tr) {
    for (const effect of tr.effects) if (effect.is(setComposing)) value = effect.value;
    return value;
  },
});

export function composing(state: EditorState): boolean {
  return state.field(composingField, false) ?? false;
}

export function compositionEnded(tr: { startState: EditorState; state: EditorState }): boolean {
  return composing(tr.startState) && !composing(tr.state);
}

const compositionTracking: Extension = [
  composingField,
  EditorView.domEventHandlers({
    compositionstart(_event, view) {
      view.dispatch({ effects: setComposing.of(true) });
      return false;
    },
    compositionend(_event, view) {
      // Let CodeMirror commit the final composition input before revealing markers again.
      queueMicrotask(() => {
        if (view.dom.isConnected) view.dispatch({ effects: setComposing.of(false) });
      });
      return false;
    },
  }),
];

/** The selection that reveals syntax: none while the editor is not focused. */
export function revealingSelection(state: EditorState): readonly Span[] {
  return state.field(focusedField, false) ? state.selection.ranges : [];
}

/** The effect the editor dispatches when it gains or loses focus; for tests. */
export function focusEffect(focused: boolean): StateEffect<boolean> {
  return setFocused.of(focused);
}

export function focusChanged(tr: { effects: readonly StateEffect<unknown>[] }): boolean {
  return tr.effects.some((e) => e.is(setFocused));
}

/** True when a selection range is inside or right against `from..to` (edges count, so
 *  a cursor just before `**` or just after `]]` shows the syntax). */
export function touches(selection: readonly Span[], from: number, to: number): boolean {
  return selection.some((r) => r.from <= to && r.to >= from);
}

// ---------------------------------------------------------------------------------------
// Widgets. Each has `text`, what it stands for, so tests can read the preview as text.

const FALLBACK_STATUSES: readonly TaskStatusDefinition[] = ["x", "X"].map((character) => ({ character, label: "Done", counts: "complete" }));

export const statusesOf = (state: EditorState) => state.facet(previewHooks).taskStatuses?.() ?? FALLBACK_STATUSES;

/** The core's toggle rule (`toggle_task`): a complete task reopens; any other takes `x`,
 *  else the first complete status declared. Null when none is declared. */
export function toggledStatus(statuses: readonly TaskStatusDefinition[], status: string): string | null {
  const complete = statuses.filter((s) => s.counts === "complete");
  if (complete.some((s) => s.character === status)) return " ";
  return (complete.find((s) => s.character === "x") ?? complete[0])?.character ?? null;
}

/** Dispatched when the status map changes. */
export const redrawTasks = StateEffect.define<null>();
export const readOnlyReconfigured = StateEffect.define<null>();
export const themeChanged = StateEffect.define<null>();

class CheckboxWidget extends WidgetType {
  constructor(readonly checked: boolean, readonly label: string) { super(); }
  get text() { return this.checked ? "☑ " : "☐ "; }
  eq(other: CheckboxWidget) { return other.checked === this.checked && other.label === this.label; }
  toDOM(view: EditorView) {
    const box = document.createElement("input");
    box.type = "checkbox";
    box.className = "cm-lp-task";
    box.checked = this.checked;
    box.setAttribute("aria-label", this.label);
    box.title = this.label;
    box.addEventListener("mousedown", (e) => e.preventDefault()); // keep the cursor where it is
    box.addEventListener("click", (e) => {
      e.preventDefault();
      if (view.state.readOnly) return;
      const at = view.posAtDOM(box);
      const status = /^\[([^\n])\]/u.exec(view.state.sliceDoc(at, at + 4))?.[1];
      const next = status === undefined ? null : toggledStatus(statusesOf(view.state), status);
      if (status === undefined || next === null) return;
      view.dispatch({
        changes: { from: at + 1, to: at + 1 + status.length, insert: next },
        annotations: Transaction.userEvent.of("task.toggle"),
      });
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

class MathWidget extends WidgetType {
  constructor(readonly tex: string) { super(); }
  get text() { return `⟨${this.tex}⟩`; }
  eq(other: MathWidget) { return other.tex === this.tex; }
  toDOM() {
    const el = document.createElement("span");
    el.className = "cm-lp-math";
    renderMath(el, this.tex, false);
    return el;
  }
}

const IMAGE = /\.(png|jpe?g|gif|webp|svg|bmp|avif)$/i;

/** `![[note]]` drawn as the note's content; `![[image.png]]` as a placeholder until the
 *  host can serve vault files to the web view. A click puts the cursor on the source. */
/** `![[pic.png|300]]` and `![alt|300](pic.png)`: a number after the bar is a width;
 *  "300x200" sets both. */
function imageSize(label: string): { width?: number; height?: number } {
  const m = /(?:^|\|)\s*(\d+)(?:x(\d+))?\s*$/.exec(label);
  return m ? { width: Number(m[1]), height: m[2] ? Number(m[2]) : undefined } : {};
}

class ImageWidget extends WidgetType {
  constructor(readonly target: string, readonly label: string) { super(); }
  get text() { return `⟨image ${this.target}⟩`; }
  eq(other: ImageWidget) { return other.target === this.target && other.label === this.label; }
  toDOM(view: EditorView) {
    const box = document.createElement("span");
    box.className = "cm-lp-image";
    const hooks = view.state.facet(previewHooks);
    const note = (text: string) => {
      box.textContent = text;
      box.classList.add("cm-lp-image-problem");
    };
    const web = /^https?:/i.test(this.target);
    const show = (url: string) => {
      const img = document.createElement("img");
      img.src = url;
      const { width, height } = imageSize(this.label);
      const alt = this.label.replace(/\|?\s*\d+(x\d+)?\s*$/, "").trim();
      img.alt = alt && alt !== this.target ? alt : this.target.split("/").pop()!;
      if (width) img.width = width;
      if (height) img.height = height;
      img.addEventListener("error", () =>
        note(web ? `Could not load the web image ${this.target}.` : `Could not show ${this.target}: not an image this window can read.`),
      );
      box.replaceChildren(img);
    };
    if (web || /^data:image\//i.test(this.target)) show(this.target);
    else if (!hooks.image) note(this.target);
    else {
      hooks.image(this.target).then(
        (r) => ("url" in r ? show(r.url) : note(r.problem)),
        () => note(`Could not load ${this.target}.`),
      );
    }
    box.addEventListener("mousedown", (e) => {
      e.preventDefault();
      view.dispatch({ selection: { anchor: view.posAtDOM(box) } });
      view.focus();
    });
    return box;
  }
  ignoreEvent() { return true; }
}

class EmbedWidget extends WidgetType {
  private observer: IntersectionObserver | undefined;
  private dispose: (() => void) | undefined;
  private disposeViews: (() => void) | undefined;
  private mountToken = 0;
  constructor(readonly target: string, readonly label: string) { super(); }
  get text() { return `⟦${this.label}⟧`; }
  eq(other: EmbedWidget) { return other.target === this.target && other.label === this.label; }
  toDOM(view: EditorView) {
    const box = document.createElement("div");
    box.className = "cm-lp-embed";
    const title = document.createElement("div");
    title.className = "cm-lp-embed-title";
    title.textContent = this.label;
    box.append(title);
    const body = document.createElement("div");
    body.className = "cm-lp-embed-body";
    box.append(body);
    const hooks = view.state.facet(previewHooks);
    const file = this.target.split("#")[0];
    let liveHost: HTMLDivElement | undefined;

    if (!hooks.embed) {
      body.textContent = "";
    } else {
      body.textContent = "Loading…";
      hooks.embed(this.target).then(
        (content) => {
          if (!box.isConnected) return;
          if (!content) body.textContent = `No note called “${file}”.`;
          else if (content.html === null) body.textContent = "Attachments are not shown yet.";
          else if (content.ambiguous) body.textContent = "This block ID matches more than one block. It is read-only.";
          else if (content.fragmentMissing) body.textContent = "This embed target is missing. It is read-only.";
          else {
            const staticView = document.createElement("div");
            staticView.className = "cm-lp-embed-static";
            showSection(staticView, content.html, content.line, content);
            if (hooks.staticViewBlock) {
              this.disposeViews?.();
              this.disposeViews = drawStaticViewBlocks(staticView, content.path, hooks.staticViewBlock);
            }
            body.replaceChildren(staticView);

            const ancestors = new Set(hooks.ancestorPaths?.() ?? []);
            const key = embedKey(content);
            if (ancestors.has(key)) {
              this.disposeViews?.();
              this.disposeViews = undefined;
              staticView.textContent = "Embed cycle stopped.";
              staticView.classList.add("cm-lp-embed-message");
              return;
            }
            if (content.blockId && !content.anchor && !content.headingPath) {
              const message = document.createElement("p");
              message.className = "cm-lp-embed-message";
              message.textContent = "This block needs a portable anchor before it can be edited. Open the source note to add one.";
              body.append(message);
            }
            if (!hooks.mountMirror || !("IntersectionObserver" in globalThis)) return;
            liveHost = document.createElement("div");
            liveHost.className = "cm-lp-embed-live";
            liveHost.hidden = true;
            body.append(liveHost);
            const nextAncestors = new Set(ancestors);
            nextAncestors.add(key);
            let isVisible = false;
            const mount = (visible: boolean) => {
              if (visible === isVisible) return;
              isVisible = visible;
              if (visible) {
                staticView.hidden = true;
                liveHost!.hidden = false;
                const token = ++this.mountToken;
                void Promise.resolve(hooks.mountMirror!(content, liveHost!, nextAncestors)).then((cleanup) => {
                  if (token !== this.mountToken || !liveHost?.isConnected) cleanup();
                  else this.dispose = cleanup;
                }).catch(() => {
                  liveHost!.textContent = "Could not open the live mirror.";
                });
              } else {
                this.mountToken++;
                this.dispose?.();
                this.dispose = undefined;
                liveHost!.textContent = "";
                liveHost!.hidden = true;
                staticView.hidden = false;
              }
            };
            this.observer = new IntersectionObserver((entries) => mount(entries.some((entry) => entry.isIntersecting)), { rootMargin: "300px" });
            this.observer.observe(box);
          }
        },
        () => { body.textContent = "Could not load this note."; },
      );
    }

    box.addEventListener("mousedown", (e) => {
      if ((e.target as Element).closest(".cm-lp-embed-live .cm-editor, .cm-lp-embed-open-source")) return;
      const link = (e.target as Element).closest("a");
      e.preventDefault();
      if (link) {
        const href = link.getAttribute("href") ?? "";
        // Web and mail addresses open on the click (linkGuard.ts).
        if (href && !href.startsWith("#") && !/^\s*(https?|mailto):/i.test(href)) hooks.followLink?.(decodeURIComponent(href));
        return;
      }
      view.dispatch({ selection: { anchor: view.posAtDOM(box) } });
      view.focus();
    });
    return box;
  }
  destroy() {
    this.observer?.disconnect();
    this.observer = undefined;
    this.mountToken++;
    this.dispose?.();
    this.dispose = undefined;
    this.disposeViews?.();
    this.disposeViews = undefined;
  }
  ignoreEvent() { return true; }
}

/** Puts the sanitised note HTML into `body`; with a line, only that heading's section
 *  (or the block on that line). The HTML was sanitised by the Rust core (ammonia). */
export function showSection(body: HTMLElement, html: string, line: number | null, content?: EmbedContent) {
  const all = document.createElement("div");
  all.innerHTML = html;
  body.textContent = "";
  if (line === null) {
    body.append(...all.childNodes);
    return;
  }
  const unanchoredBlock = Boolean(content?.blockId && content.ordinal != null && !content.anchor && !content.headingPath);
  if (content?.anchor || unanchoredBlock) {
    const sourceRange = (element: Element): { start: number; end: number } | null => {
      const match = /^(\d+):\d+-(\d+):\d+$/.exec(element.getAttribute("data-sourcepos") ?? "");
      return match ? { start: Number(match[1]), end: Number(match[2]) } : null;
    };
    const candidates = [...all.querySelectorAll("[data-sourcepos]")].filter((element) => {
      const range = sourceRange(element);
      return range && range.start <= line && range.end >= line;
    });
    candidates.sort((a, b) => {
      const left = sourceRange(a)!;
      const right = sourceRange(b)!;
      return left.end - left.start - (right.end - right.start)
        || depthOf(b, all) - depthOf(a, all);
    });
    const block = unanchoredBlock
      ? candidates.find((element) => element.tagName === "LI") ?? candidates[0]
      : candidates[0];
    if (!block) return;
    if (block.tagName === "LI") {
      const list = document.createElement("ul");
      list.append(block.cloneNode(true));
      body.append(list);
      return;
    }
    if (!/^H[1-6]$/.test(block.tagName)) {
      body.append(block.cloneNode(true));
      return;
    }
  }
  const blocks = [...all.children] as HTMLElement[];
  const startOf = (el: HTMLElement) => parseInt(el.dataset.sourcepos ?? "0", 10);
  let i = blocks.findIndex((el, k) => startOf(el) <= line && (k + 1 >= blocks.length || startOf(blocks[k + 1]) > line));
  if (i < 0) i = 0;
  const first = blocks[i];
  const level = /^H([1-6])$/.exec(first.tagName)?.[1];
  const picked = [first];
  if (level) {
    for (let k = i + 1; k < blocks.length; k++) {
      const l = /^H([1-6])$/.exec(blocks[k].tagName)?.[1];
      if (l && l <= level) break;
      picked.push(blocks[k]);
    }
  }
  body.append(...picked);
}

function depthOf(element: Element, root: Element): number {
  let depth = 0;
  for (let current: Element | null = element; current && current !== root; current = current.parentElement) depth++;
  return depth;
}

const hide = Decoration.replace({});
const markClass = (cls: string) => Decoration.mark({ class: cls });
const layoutNodes = new Set(["Embed", "Image", "InlineMath", "HorizontalRule"]);
type DecorationKind = "all" | "inline" | "layout" | "multiline";

// ---------------------------------------------------------------------------------------
// Building the decorations

const HTML_TAG = /^<(\/)?([a-zA-Z][a-zA-Z0-9-]*)([^>]*?)(\/)?>$/;
const INLINE_HTML = new Set([
  "span", "font", "kbd", "sup", "sub", "u", "ins", "del", "s", "mark", "b", "strong", "i", "em",
  "small", "big", "code", "q", "cite", "var", "samp", "abbr", "dfn", "time", "bdi", "bdo",
]);

const CALLOUT = /^\[!([A-Za-z0-9_-]+)\][+-]?[ \t]*/;

/** Front matter end (0 when the note has none). */
export function frontmatterEnd(state: EditorState): number {
  return readFrontMatter(state.doc)?.end ?? 0;
}

function buildDecorationSets(
  state: EditorState,
  selection: readonly Span[] = revealingSelection(state),
  ranges: readonly Span[] = [{ from: 0, to: state.doc.length }],
  tree: Tree = syntaxTree(state),
  /** Collects HTML fragments not yet sanitised, for the caller to request. */
  unsanitized: string[] = [],
  kind: DecorationKind = "all",
): { decorations: DecorationSet; atomic: DecorationSet } {
  const doc = state.doc;
  const out: Range<Decoration>[] = [];
  const atomic: Range<Decoration>[] = [];
  const lineOf = (pos: number) => doc.lineAt(pos).number;
  const isActive = (from: number, to: number) => {
    const first = doc.lineAt(from).from;
    const last = doc.lineAt(to).to;
    return selection.some((range) => range.from <= last && range.to >= first);
  };
  const eachLine = (from: number, to: number, fn: (line: { from: number; to: number; number: number; text: string }) => void) => {
    for (let n = lineOf(from), last = lineOf(to); n <= last; n++) fn(doc.line(n));
  };
  const add = (from: number, to: number, deco: Decoration) => {
    if (to < from || (to === from && !deco.spec.widget)) return;
    const multiline = doc.sliceString(from, to).includes("\n");
    if (kind === "inline" && multiline) return;
    if (kind === "multiline" && !multiline) return;
    // A plugin may not hide a line break; nothing here should, but never try.
    if ((deco === hide || deco.spec.widget) && multiline && kind !== "layout") return;
    const range = deco.range(from, to);
    out.push(range);
    if (deco === hide || deco.spec.widget) atomic.push(range);
  };
  const addLine = (pos: number, cls: string, attributes?: Record<string, string>) => {
    if (kind !== "multiline") out.push(Decoration.line({ class: cls, attributes }).range(doc.lineAt(pos).from));
  };
  /** End of the spaces after `pos` on its line. */
  const spacesAfter = (pos: number) => {
    let end = pos;
    const lineEnd = doc.lineAt(pos).to;
    while (end < lineEnd && /[ \t]/.test(doc.sliceString(end, end + 1))) end++;
    return end;
  };
  const codeLines = new Set<number>();
  const htmlTags: Span[] = [];

  const fm = frontmatterEnd(state);

  for (const { from, to } of ranges) {
    tree.iterate({
      from,
      to,
      enter(ref) {
        const node = ref.node;
        const name = node.name;
        if (name === "Document") return;
        if ((kind === "inline" || kind === "multiline") && layoutNodes.has(name)) return false;
        if (kind === "layout" && !layoutNodes.has(name)) {
          if (name === "FencedCode" || name === "CodeBlock" || name === "HTMLBlock" || name === "CommentBlock") return false;
          return;
        }
        if (node.from < fm) return false; // properties are drawn by blocks.ts

        const heading = /^ATXHeading(\d)$/.exec(name) ?? /^SetextHeading(\d)$/.exec(name);
        if (heading) {
          addLine(node.from, `cm-lp-heading cm-lp-h${heading[1]}`);
          return;
        }

        switch (name) {
          case "HeaderMark": {
            const parent = node.parent!;
            if (!parent.name.startsWith("ATXHeading") || isActive(parent.from, parent.to)) return;
            if (node.from === parent.from) add(node.from, spacesAfter(node.to), hide);
            else add(Math.max(parent.from, node.from - 1), node.to, hide); // closing `##`
            return;
          }
          case "EmphasisMark":
          case "StrikethroughMark":
          case "HighlightMark":
          case "WikilinkMark":
          case "FootnoteMark": {
            const parent = node.parent!;
            if (parent.name === "FootnoteDefinition") return;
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
          case "PercentComment":
          case "Comment": // <!-- inline HTML comment -->
            add(node.from, node.to, markClass("cm-lp-comment"));
            return false;
          case "Tag":
            add(node.from, node.to, markClass("cm-lp-tag"));
            return false;
          case "BlockId": // stays visible, but quiet
            add(node.from, node.to, markClass("cm-lp-blockid"));
            return false;
          case "FootnoteRef":
            add(node.from, node.to, markClass("cm-lp-footnote"));
            return;
          case "FootnoteDefinition": {
            // The label stays as written ("[^1]:"); the text after it is drawn as usual.
            addLine(node.from, "cm-lp-footnote-def");
            const marks = node.getChildren("FootnoteMark");
            const labelEnd = marks.length > 1 ? marks[1].to : node.from;
            add(node.from, labelEnd, markClass("cm-lp-footnote"));
            return;
          }
          case "InlineMath":
            if (isActive(node.from, node.to)) add(node.from, node.to, markClass("cm-lp-math-source"));
            else add(node.from, node.to, Decoration.replace({ widget: new MathWidget(doc.sliceString(node.from + 1, node.to - 1)) }));
            return false;
          case "Escape":
            if (!isActive(node.from, node.to)) add(node.from, node.from + 1, hide);
            return false;
          case "Link":
            // Bracketed text with no destination ("[#tag]") is not a link: draw what is in it.
            return link(node) ? false : undefined;
          case "Wikilink":
            wikilink(node);
            return false;
          case "Embed":
            embed(node);
            return false;
          case "Image":
            if (isActive(node.from, node.to)) add(node.from, node.to, markClass("cm-lp-embed-source"));
            else {
              const url = node.getChild("URL");
              const src = url ? doc.sliceString(url.from, url.to).replace(/^<(.*)>$/, "$1") : "";
              const altEnd = node.getChildren("LinkMark")[1]?.from ?? node.from + 2;
              const alt = doc.sliceString(node.from + 2, altEnd);
              add(node.from, node.to, Decoration.replace({ widget: new ImageWidget(src, alt) }));
            }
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
            const status = doc.sliceString(node.from + 1, node.to - 1);
            const declared = statusesOf(state).find((s) => s.character === status);
            const checked = declared?.counts === "complete";
            if (checked) addLine(node.from, "cm-lp-task-done");
            if (!isActive(mark ? mark.from : node.from, node.to)) {
              add(node.from, spacesAfter(node.to), Decoration.replace({ widget: new CheckboxWidget(checked, declared?.label ?? (status === " " ? "Not done" : `Status ${status}`)) }));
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
          case "MathBlock":
            eachLine(node.from, node.to, (l) => {
              codeLines.add(l.number);
              addLine(l.from, name === "Table" ? "cm-lp-table" : "cm-lp-math-block-source");
            });
            return false;
          case "HTMLBlock":
          case "CommentBlock":
            eachLine(node.from, node.to, (l) => {
              codeLines.add(l.number);
              addLine(l.from, name === "CommentBlock" ? "cm-lp-comment" : "cm-lp-html-source");
            });
            return false;
          case "HTMLTag":
            htmlTags.push({ from: node.from, to: node.to });
            return false;
        }
      },
    });
  }

  function linkClass(target: SyntaxNode | null): string {
    const missing = target && state.facet(previewHooks).missingLinks?.().has(doc.sliceString(target.from, target.to).trim());
    return missing ? "cm-lp-link cm-lp-link-missing" : "cm-lp-link";
  }

  /** Draws `node` if it is a link; false when what is inside it is ordinary text. */
  function link(node: SyntaxNode): boolean {
    const marks = node.getChildren("LinkMark");
    if (doc.sliceString(node.from, node.from + 2) === "[^") {
      // `[^1]: …` at the start of a line: a footnote definition.
      if (doc.sliceString(node.to, node.to + 1) === ":" && doc.lineAt(node.from).from === node.from) addLine(node.from, "cm-lp-footnote-def");
      return true;
    }
    // Only inline links (`[text](destination)`); `[text]` and `[text][ref]` stay as written.
    if (marks.length < 3 || !node.getChild("URL")) return false;
    add(marks[0].to, marks[1].from, markClass(linkClass(node.getChild("URL"))));
    if (!isActive(node.from, node.to)) {
      add(marks[0].from, marks[0].to, hide);
      add(marks[1].from, node.to, hide); // `](destination "title")`
    }
    return true;
  }

  function wikilink(node: SyntaxNode) {
    const target = node.getChild("WikilinkTarget");
    const alias = node.getChild("WikilinkAlias");
    const label = alias ?? target;
    const relation = node.getChild("WikilinkRelation");
    const stated = relation && target
      ? splitRelation(doc.sliceString(relation.from, target.to)).relation
      : null;
    // A typed link says which relation it states on hover, and a theme can style by it.
    const cls = linkClass(target);
    const mark = stated ? Decoration.mark({ class: cls, attributes: { "data-relation": stated, title: stated } }) : markClass(cls);
    if (label) add(label.from, label.to, mark);
    if (isActive(node.from, node.to)) return;
    const marks = node.getChildren("WikilinkMark");
    if (alias && target) {
      add(marks[0].from, alias.from, hide); // `[[name:: target|`
      add(alias.to, node.to, hide);
    } else {
      for (const m of marks) add(m.from, m.to, hide);
      if (relation) add(relation.from, relation.to, hide);
    }
  }

  function embed(node: SyntaxNode) {
    if (isActive(node.from, node.to)) {
      add(node.from, node.to, markClass("cm-lp-embed-source"));
      return;
    }
    const target = node.getChild("WikilinkTarget");
    const alias = node.getChild("WikilinkAlias");
    if (!target) return;
    const t = doc.sliceString(target.from, target.to).trim();
    const label = alias ? doc.sliceString(alias.from, alias.to).trim() : t;
    const widget = IMAGE.test(t.split("#")[0]) ? new ImageWidget(t, label) : new EmbedWidget(t, label);
    add(node.from, node.to, Decoration.replace({ widget, block: true }));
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

  /** List items get a hanging indent, so wrapped lines line up with the text after the
   *  marker. Bullets draw as dots, numbers stay as typed. */
  function listMark(node: SyntaxNode) {
    const item = node.parent;
    if (!item) return;
    const line = doc.lineAt(node.from);
    const ordered = item.parent?.name === "OrderedList";
    const task = item.getChild("Task");
    const marker = task && task.from <= line.to ? task.getChild("TaskMarker") : null;
    const markEnd = spacesAfter(node.to);

    const lead = line.text.slice(0, node.from - line.from);
    if (/^[ \t]*$/.test(lead)) {
      const cols = [...lead].reduce((n, ch) => n + (ch === "\t" ? 4 : 1), 0);
      addLine(line.from, "cm-lp-list", { style: `--lp-indent: ${cols}` });
      if (cols > 0) add(line.from, node.from, Decoration.mark({ class: "cm-lp-indent", attributes: { style: `--lp-indent: ${cols}` } }));
    }

    if (ordered) {
      add(node.from, markEnd, markClass("cm-lp-number"));
      return;
    }
    if (isActive(node.from, marker ? marker.to : node.to)) return;
    if (marker) add(node.from, markEnd, hide);
    else add(node.from, markEnd, Decoration.replace({ widget: new TextWidget("•", "cm-lp-bullet") }));
  }

  inlineHtml(htmlTags);

  /** Inline HTML tag pairs on one line (`<kbd>`, `<sup>`, `<span style="…">`…): the text
   *  between them is drawn inside that element, with its attributes as the Rust sanitiser
   *  returned them (styles kept; handlers and the like removed), and the tags hide unless
   *  the cursor is on them. Until the sanitiser has answered, the element is drawn
   *  without attributes. Tags that are not inline text formatting stay as written. */
  function inlineHtml(tags: Span[]) {
    const open: { name: string; tag: Span; attrs: string }[] = [];
    for (const tag of tags) {
      const m = HTML_TAG.exec(doc.sliceString(tag.from, tag.to));
      if (!m) continue;
      const [, closing, rawName, attrs, selfClosing] = m;
      const name = rawName.toLowerCase();
      if (name === "br" && !closing && !attrs.trim()) {
        add(tag.from, tag.to, markClass("cm-lp-html-br"));
        continue;
      }
      if (!INLINE_HTML.has(name) || selfClosing) continue;
      if (!closing) {
        open.push({ name, tag, attrs: attrs.trim() });
        continue;
      }
      const i = open.map((o) => o.name).lastIndexOf(name);
      if (i < 0) continue;
      const start = open[i].tag;
      const attributes = sanitizedAttributes(name, open[i].attrs, unsanitized);
      open.length = i;
      if (doc.lineAt(start.from).number !== doc.lineAt(tag.to).number) continue;
      attributes.class = `cm-lp-html cm-lp-html-${name}${attributes.class ? ` ${attributes.class}` : ""}`;
      add(start.to, tag.from, Decoration.mark({ tagName: name, attributes }));
      if (!isActive(start.from, tag.to)) {
        add(start.from, start.to, hide);
        add(tag.from, tag.to, hide);
      }
    }
  }

  return { decorations: Decoration.set(out, true), atomic: Decoration.set(atomic, true) };
}

/** Builds the requested live preview decorations; the ViewPlugin uses only inline ranges. */
export function buildDecorations(
  state: EditorState,
  selection: readonly Span[] = revealingSelection(state),
  ranges: readonly Span[] = [{ from: 0, to: state.doc.length }],
  tree: Tree = syntaxTree(state),
  unsanitized: string[] = [],
): DecorationSet {
  return buildDecorationSets(state, selection, ranges, tree, unsanitized).decorations;
}

function stateFieldDecorations(state: EditorState, kind: "layout" | "multiline", ranges?: readonly Span[]): DecorationSet {
  const tree = ensureSyntaxTree(state, state.doc.length, 5000) ?? syntaxTree(state);
  return buildDecorationSets(state, revealingSelection(state), ranges, tree, [], kind).decorations;
}

// The read-only compartment changes editing behavior without changing decorations.
export function decorationsNeedFullRebuild(tr: Transaction): boolean {
  return tr.effects.some((effect) => effect.is(themeChanged)) ||
    (tr.reconfigured && !tr.effects.some((effect) => effect.is(readOnlyReconfigured)));
}

type FieldDecorationState = { decorations: DecorationSet; pending: Span[]; fullRebuildPending: boolean };

function syntaxChangeSpans(before: SyntaxNode, after: SyntaxNode): Span[] {
  const changed: Span[] = [];
  function compare(left: SyntaxNode, right: SyntaxNode, root = false) {
    if (left.tree && left.tree === right.tree) return;
    if (left.name !== right.name || left.from !== right.from || (!root && left.to !== right.to)) {
      changed.push({ from: Math.min(left.from, right.from), to: Math.max(left.to, right.to) });
      return;
    }
    let oldChild = left.firstChild;
    let newChild = right.firstChild;
    while (oldChild && newChild) {
      if (oldChild.name !== newChild.name || oldChild.from !== newChild.from || oldChild.to !== newChild.to) {
        changed.push({ from: Math.min(oldChild.from, newChild.from), to: Math.max(left.to, right.to) });
        return;
      }
      compare(oldChild, newChild);
      oldChild = oldChild.nextSibling;
      newChild = newChild.nextSibling;
    }
    if (oldChild || newChild) changed.push({ from: (oldChild ?? newChild)!.from, to: Math.max(left.to, right.to) });
  }
  compare(before, after, true);
  return mergeSpans(changed);
}

function updateFieldDecorations(value: FieldDecorationState, tr: Transaction, kind: "layout" | "multiline"): FieldDecorationState {
  const mapped = value.decorations.map(tr.changes);
  const startTree = syntaxTree(tr.startState);
  const nextTree = syntaxTree(tr.state);
  const parsed = !tr.docChanged && startTree !== nextTree
    ? syntaxChangeSpans(startTree.topNode, nextTree.topNode)
    : [];
  const changed = [...transactionSpans(tr), ...parsed];
  if (composing(tr.state)) {
    const pending = mapSpans(value.pending, tr);
    pending.push(...changed);
    if (tr.selection || focusChanged(tr)) pending.push(...selectionChangeSpans(tr));
    return {
      decorations: mapped,
      pending: mergeSpans(pending),
      fullRebuildPending: value.fullRebuildPending || decorationsNeedFullRebuild(tr),
    };
  }
  const fullRebuild = decorationsNeedFullRebuild(tr);
  if (fullRebuild || value.fullRebuildPending) {
    return { decorations: stateFieldDecorations(tr.state, kind), pending: [], fullRebuildPending: false };
  }

  const spans = [
    ...(compositionEnded(tr) ? mapSpans(value.pending, tr) : []),
    ...changed,
    ...((tr.selection || focusChanged(tr)) ? selectionChangeSpans(tr) : []),
  ];
  if (!spans.length) return { decorations: mapped, pending: [], fullRebuildPending: false };
  const rebuild = syntaxSpans(tr.state, spans);
  const additions = stateFieldDecorations(tr.state, kind, rebuild);
  return { decorations: replaceRanges(mapped, additions, rebuild, tr.state.doc.length), pending: [], fullRebuildPending: false };
}

/** Widgets and replacement ranges that can affect layout are computed in editor state. */
const layoutField = StateField.define<FieldDecorationState>({
  create: (state) => ({ decorations: stateFieldDecorations(state, "layout"), pending: [], fullRebuildPending: false }),
  update: (value, tr) => updateFieldDecorations(value, tr, "layout"),
  provide: (field) => EditorView.decorations.from(field, (value) => value.decorations),
});

/** Multi-line marks are state-backed too; the viewport plugin only handles inline ranges. */
const multilineField = StateField.define<FieldDecorationState>({
  create: (state) => ({ decorations: stateFieldDecorations(state, "multiline"), pending: [], fullRebuildPending: false }),
  update: (value, tr) => updateFieldDecorations(value, tr, "multiline"),
  provide: (field) => EditorView.decorations.from(field, (value) => value.decorations),
});

/** An inline tag's attributes, through the sanitiser's cache; while not yet cleaned, none
 *  (and the fragment is added to `unsanitized`). */
function sanitizedAttributes(name: string, attrs: string, unsanitized: string[]): Record<string, string> {
  if (!attrs) return {};
  const fragment = `<${name} ${attrs}></${name}>`;
  const html = cleaned(fragment);
  if (html === undefined) {
    unsanitized.push(fragment);
    return {};
  }
  return openingAttributes(html, name);
}

const htmlCleaned = StateEffect.define<null>();

/** The whole document, fully parsed; for tests and short notes. */
export function previewOf(state: EditorState, selection: readonly Span[] = revealingSelection(state)): DecorationSet {
  const tree = ensureSyntaxTree(state, state.doc.length, 5000) ?? syntaxTree(state);
  return buildDecorations(state, selection, undefined, tree);
}

function rangesOf(set: DecorationSet, length: number): Range<Decoration>[] {
  const ranges: Range<Decoration>[] = [];
  set.between(0, length, (from, to, value) => {
    ranges.push(value.range(from, to));
  });
  return ranges;
}

export function mergeSpans(spans: Span[]): Span[] {
  const sorted = spans.filter((s) => s.to >= s.from).sort((a, b) => a.from - b.from || a.to - b.to);
  const merged: { from: number; to: number }[] = [];
  for (const span of sorted) {
    const last = merged[merged.length - 1];
    if (last && span.from <= last.to + 1) last.to = Math.max(last.to, span.to);
    else merged.push({ from: span.from, to: span.to });
  }
  return merged;
}

export function mapSpans(spans: readonly Span[], tr: Transaction): Span[] {
  return spans.map(({ from, to }) => ({ from: tr.changes.mapPos(from, -1), to: tr.changes.mapPos(to, 1) }));
}

function lineSpan(state: EditorState, from: number, to: number): Span {
  const doc = state.doc;
  const first = doc.lineAt(Math.min(from, doc.length)).number;
  const last = doc.lineAt(Math.min(to, doc.length)).number;
  return {
    from: doc.line(Math.max(1, first - 1)).from,
    to: doc.line(Math.min(doc.lines, last + 1)).to,
  };
}

export function syntaxSpans(state: EditorState, spans: readonly Span[]): Span[] {
  const doc = state.doc;
  const tree = ensureSyntaxTree(state, doc.length, 5000) ?? syntaxTree(state);
  const out: Span[] = [];
  for (const span of spans) {
    const from = Math.min(span.from, doc.length);
    const to = Math.min(span.to, doc.length);
    let found = false;
    tree.iterate({
      from,
      to,
      enter(ref) {
        if (ref.node.parent?.name === "Document") {
          out.push({ from: ref.from, to: ref.to });
          found = true;
          return false;
        }
      },
    });
    if (!found) out.push({ from, to });
  }
  return mergeSpans(out);
}

export function transactionSpans(tr: Transaction): Span[] {
  const out: Span[] = [];
  tr.changes.iterChangedRanges((fromA, toA, fromB, toB) => {
    const before = syntaxSpans(tr.startState, [lineSpan(tr.startState, fromA, toA)]);
    out.push(...mapSpans(before, tr));
    out.push(...syntaxSpans(tr.state, [lineSpan(tr.state, fromB, toB)]));
  });
  return mergeSpans(out);
}

function selectionChangeSpans(tr: Transaction): Span[] {
  const old = mapSpans(selectionSpans(tr.startState), tr);
  return syntaxSpans(tr.state, [...old, ...selectionSpans(tr.state)]);
}

function visibleSpans(spans: Span[], view: EditorView): Span[] {
  const clipped: Span[] = [];
  const viewport = view.viewport;
  for (const span of spans) {
    const from = Math.max(span.from, viewport.from);
    const to = Math.min(span.to, viewport.to);
    if (from <= to) clipped.push({ from, to });
  }
  return mergeSpans(clipped);
}

function selectionSpans(state: EditorState): Span[] {
  return revealingSelection(state).map(({ from, to }) => ({
    from: state.doc.lineAt(from).from,
    to: state.doc.lineAt(to).to,
  }));
}

export function changedLineSpans(transactions: readonly Transaction[]): Span[] {
  const spans: Span[] = [];
  for (let i = 0; i < transactions.length; i++) {
    let changed = transactionSpans(transactions[i]!);
    for (let j = i + 1; j < transactions.length; j++) changed = mapSpans(changed, transactions[j]!);
    spans.push(...changed);
  }
  return mergeSpans(spans);
}

export function replaceRanges(current: DecorationSet, addition: DecorationSet, spans: Span[], length: number): DecorationSet {
  if (spans.length === 0) return current;
  const from = Math.min(...spans.map((s) => s.from));
  const to = Math.max(...spans.map((s) => s.to));
  const kept = current.update({
    filterFrom: from,
    filterTo: to,
    filter: (a, b) => !spans.some((span) => a <= span.to && b >= span.from),
  });
  return kept.update({ add: rangesOf(addition, length), sort: true });
}

// Full rebuilds replace all decorations in this inline layer's view.viewport (including CodeMirror's
// margin), not the whole document.
class LivePreviewPlugin {
    decorations: DecorationSet;
    atomicRanges: DecorationSet;
    private refreshAfterComposition = false;
    private redrawing = false;
    private destroyed = false;

    constructor(view: EditorView) {
      const built = this.build(view, [view.viewport]);
      this.decorations = built.decorations;
      this.atomicRanges = built.atomic;
    }

    update(update: ViewUpdate) {
      const isComposing = composing(update.state) || update.view.composing || update.view.compositionStarted;
      if (isComposing) {
        this.decorations = this.decorations.map(update.changes);
        this.atomicRanges = this.atomicRanges.map(update.changes);
        this.refreshAfterComposition = true;
        return;
      }
      if (this.refreshAfterComposition || compositionEnded(update)) {
        this.refreshAfterComposition = false;
        this.refreshVisible(update.view);
        return;
      }
      if (
        update.viewportChanged ||
        update.transactions.some((tr) => decorationsNeedFullRebuild(tr) || tr.effects.some((effect) => effect.is(htmlCleaned) || effect.is(redrawTasks))) ||
        (!update.docChanged && syntaxTree(update.startState) !== syntaxTree(update.state))
      ) {
        this.refreshVisible(update.view);
        return;
      }

      if (update.docChanged) {
        this.decorations = this.decorations.map(update.changes);
        this.atomicRanges = this.atomicRanges.map(update.changes);
      }
      const spans = update.docChanged ? changedLineSpans(update.transactions) : [];
      if (update.selectionSet || update.transactions.some(focusChanged)) {
      const old = selectionSpans(update.startState).map(({ from, to }) => {
        const start = update.changes.mapPos(from, 1);
        const end = update.changes.mapPos(to, -1);
        return { from: update.state.doc.lineAt(Math.min(start, update.state.doc.length)).from, to: update.state.doc.lineAt(Math.min(end, update.state.doc.length)).to };
      });
      spans.push(...old, ...selectionSpans(update.state));
      }
      this.refreshRanges(update.view, spans, update.docChanged);
    }

    destroy() {
      this.destroyed = true;
    }

    private refreshVisible(view: EditorView) {
      const built = this.build(view, [view.viewport]);
      this.decorations = built.decorations;
      this.atomicRanges = built.atomic;
    }

    private refreshRanges(view: EditorView, ranges: Span[], includeVisible = false) {
      const changed = syntaxSpans(view.state, ranges);
      const spans = includeVisible
        ? mergeSpans([...changed, view.viewport])
        : visibleSpans(changed, view);
      if (!spans.length) return;
      const built = this.build(view, spans);
      this.decorations = replaceRanges(this.decorations, built.decorations, spans, view.state.doc.length);
      this.atomicRanges = replaceRanges(this.atomicRanges, built.atomic, spans, view.state.doc.length);
    }

    private build(view: EditorView, ranges: readonly Span[]) {
      const unsanitized: string[] = [];
      const tree = ensureSyntaxTree(view.state, view.state.doc.length, 5000) ?? syntaxTree(view.state);
      const built = buildDecorationSets(view.state, revealingSelection(view.state), ranges, tree, unsanitized, "inline");
      const sanitize = view.state.facet(previewHooks).sanitize;
      if (sanitize) {
        for (const fragment of unsanitized) {
          requestClean(sanitize, fragment, (html) => {
            if (html === null || this.redrawing) return;
            this.redrawing = true;
            queueMicrotask(() => {
              this.redrawing = false;
              if (!this.destroyed && view.dom.isConnected) view.dispatch({ effects: htmlCleaned.of(null) });
            });
          });
        }
      }
      return built;
    }
}

export const livePreviewPlugin: ViewPlugin<LivePreviewPlugin> = ViewPlugin.fromClass(
  LivePreviewPlugin,
  {
    decorations: (plugin) => plugin.decorations,
    provide: () => EditorView.atomicRanges.of((view) => view.plugin(livePreviewPlugin)?.atomicRanges ?? Decoration.none),
  },
);

export function livePreview(): Extension {
  return [
    focusTracking,
    compositionTracking,
    layoutField,
    multilineField,
    livePreviewPlugin,
    EditorView.editorAttributes.of({ class: "cm-live-preview" }),
  ];
}
