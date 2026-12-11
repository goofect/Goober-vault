// Live preview blocks that replace whole lines: the properties panel (front matter),
// tables, $$math$$ blocks and fenced `view` blocks (6.3). They show their Markdown while the cursor is in them
// (tables and math: in or right against them; properties: on a YAML line, which the
// panel's "Edit as YAML" gives), and are drawn otherwise.
//
// Block decorations that cover line breaks must come from a state field, not a view
// plugin, which is why these are separate from livePreview.ts.

import { syntaxTree } from "@codemirror/language";
import { type EditorState, type Extension, type Range, StateField, type Transaction } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, WidgetType } from "@codemirror/view";
import { renderInline } from "./inlineRender";
import { compositionEnded, composing, focusChanged, previewHooks, revealingSelection, type Span, touches } from "./livePreview";
import { requestClean } from "./sanitize";
import { renderMath } from "./math";
import { type FrontMatter, readFrontMatter } from "./properties";

type Block =
  | { kind: "properties"; from: number; to: number; fm: FrontMatter; firstLineEnd: number }
  | { kind: "table" | "math" | "html"; from: number; to: number }
  | { kind: "view"; from: number; to: number; ordinal: number; body: string };

/** The info word that marks a fenced block as a view; the core uses the same rule. */
const VIEW_FENCE_INFO = "view";

function findBlocks(state: EditorState): Block[] {
  const doc = state.doc;
  const blocks: Block[] = [];
  const fm = readFrontMatter(doc);
  if (fm) blocks.push({ kind: "properties", from: 0, to: fm.end, fm, firstLineEnd: doc.line(1).to });
  let viewOrdinal = 0;
  syntaxTree(state).iterate({
    enter(n) {
      if (n.name === "Table" || n.name === "MathBlock") {
        if (!fm || n.from > fm.end) {
          blocks.push({ kind: n.name === "Table" ? "table" : "math", from: doc.lineAt(n.from).from, to: doc.lineAt(n.to).to });
        }
        return false;
      }
      if (n.name === "HTMLBlock") {
        if (!fm || n.from > fm.end) blocks.push({ kind: "html", from: doc.lineAt(n.from).from, to: doc.lineAt(n.to).to });
        return false;
      }
      if (n.name === "FencedCode" && (!fm || n.from > fm.end)) {
        const info = n.node.getChild("CodeInfo");
        if (info && doc.sliceString(info.from, info.to).trim().split(/\s+/)[0] === VIEW_FENCE_INFO) {
          const text = n.node.getChild("CodeText");
          blocks.push({
            kind: "view",
            from: doc.lineAt(n.from).from,
            to: doc.lineAt(n.to).to,
            ordinal: viewOrdinal++,
            body: text ? doc.sliceString(text.from, text.to) : "",
          });
        }
        return false;
      }
      if (n.name === "FencedCode" || n.name === "CodeBlock") return false;
    },
  });
  return blocks;
}

function isRevealed(b: Block, selection: readonly Span[]): boolean {
  if (b.kind === "properties") return selection.some((r) => r.to > b.firstLineEnd && r.from <= b.fm.insertAt);
  return touches(selection, b.from, b.to);
}

function decorate(state: EditorState, blocks: Block[]): DecorationSet {
  const selection = revealingSelection(state);
  const doc = state.doc;
  const out: Range<Decoration>[] = [];
  for (const b of blocks) {
    if (isRevealed(b, selection)) {
      if (b.kind === "properties") {
        for (let n = 1; n <= doc.lineAt(b.to).number; n++) out.push(Decoration.line({ class: "cm-lp-frontmatter" }).range(doc.line(n).from));
      }
      continue;
    }
    const source = doc.sliceString(b.from, b.to);
    const widget =
      b.kind === "properties"
        ? new PropertiesWidget(b.fm, source)
        : b.kind === "table"
          ? new TableWidget(source)
          : b.kind === "html"
            ? new HtmlBlockWidget(source)
            : b.kind === "view"
              ? new ViewBlockWidget(b.ordinal, b.body)
              : new MathBlockWidget(source);
    out.push(Decoration.replace({ widget, block: true }).range(b.from, b.to));
  }
  return Decoration.set(out, true);
}

const blockField = StateField.define<{ blocks: Block[]; deco: DecorationSet }>({
  create(state) {
    const blocks = findBlocks(state);
    return { blocks, deco: decorate(state, blocks) };
  },
  update(value, tr: Transaction) {
    if (composing(tr.state)) return tr.docChanged ? { blocks: value.blocks, deco: value.deco.map(tr.changes) } : value;
    if (tr.docChanged || syntaxTree(tr.startState) !== syntaxTree(tr.state) || compositionEnded(tr)) {
      const blocks = findBlocks(tr.state);
      return { blocks, deco: decorate(tr.state, blocks) };
    }
    if (tr.selection || focusChanged(tr)) return { blocks: value.blocks, deco: decorate(tr.state, value.blocks) };
    return value;
  },
  provide: (f) => EditorView.decorations.from(f, (v) => v.deco),
});

export function blockPreview(): Extension {
  return blockField;
}

/** The block decorations in effect; for tests. */
export function blockDecorations(state: EditorState): DecorationSet {
  return state.field(blockField).deco;
}

/** Moves the cursor to `pos` and focuses the editor, which reveals the source there. */
function editAt(view: EditorView, pos: number) {
  view.dispatch({ selection: { anchor: pos }, scrollIntoView: true });
  view.focus();
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

// ---------------------------------------------------------------------------------------
// Properties

class PropertiesWidget extends WidgetType {
  constructor(readonly fm: FrontMatter, readonly source: string) { super(); }
  get text() { return `⟦properties: ${this.fm.properties.map((p) => p.key).join(", ")}⟧`; }
  eq(other: PropertiesWidget) { return other.source === this.source; }
  ignoreEvent() { return true; }

  toDOM(view: EditorView) {
    const box = el("div", "cm-lp-properties");
    box.setAttribute("role", "group");
    box.setAttribute("aria-label", "Properties");

    for (const p of this.fm.properties) {
      const facet = el("div", "cm-lp-facet");
      facet.append(el("span", "cm-lp-facet-key", p.key));
      if (p.kind === "complex") {
        const raw = el("button", "cm-lp-facet-raw", p.value.split("\n").slice(1).join(" ").trim() || "Edit YAML");
        raw.title = "Edit the properties as YAML";
        raw.addEventListener("click", () => editAt(view, p.from));
        facet.append(raw);
      } else {
        const value = p.kind === "list" ? p.items.join(", ") : p.value || "Empty";
        facet.append(el("span", "cm-lp-property-value", value));
      }
      box.append(facet);
    }

    const yaml = el("button", "cm-lp-facet-yaml", "Edit YAML");
    yaml.title = "Edit the properties as YAML";
    yaml.addEventListener("click", () => editAt(view, this.fm.properties[0]?.from ?? this.fm.insertAt));
    box.append(yaml);
    return box;
  }
}

// ---------------------------------------------------------------------------------------
// Tables

interface Cell { text: string; offset: number }

/** Cells of one table row, with each cell's offset from the table's start. */
function cellsOf(line: string, lineOffset: number): Cell[] {
  const cells: Cell[] = [];
  let start = 0;
  let i = 0;
  const lead = /^\s*(?:>\s?)*\s*/.exec(line)![0].length;
  i = lead;
  if (line[i] === "|") i++;
  start = i;
  for (; i <= line.length; i++) {
    if (i === line.length || (line[i] === "|" && line[i - 1] !== "\\")) {
      const raw = line.slice(start, i);
      if (i < line.length || raw.trim() !== "") {
        const trimmed = raw.trim();
        cells.push({ text: trimmed.replace(/\\\|/g, "|"), offset: lineOffset + start + (raw.length - raw.trimStart().length) });
      }
      start = i + 1;
    }
  }
  return cells;
}

class TableWidget extends WidgetType {
  constructor(readonly source: string) { super(); }
  get text() { return `⟦table⟧`; }
  eq(other: TableWidget) { return other.source === this.source; }
  ignoreEvent() { return true; }

  toDOM(view: EditorView) {
    const lines = this.source.split(/\r\n|\r|\n/);
    let offset = 0;
    const rows = lines.map((l) => {
      const cells = cellsOf(l, offset);
      offset += l.length + 1;
      return cells;
    });
    const align = (rows[1] ?? []).map((c) => {
      const t = c.text.replace(/\s/g, "");
      return t.startsWith(":") && t.endsWith(":") ? "center" : t.endsWith(":") ? "right" : "left";
    });

    const wrap = el("div", "cm-lp-table-wrap");
    const table = el("table", "cm-lp-table-widget");
    const fill = (row: HTMLTableRowElement, cells: Cell[], tag: "th" | "td") => {
      const width = Math.max(align.length, cells.length);
      for (let k = 0; k < width; k++) {
        const cell = el(tag);
        const c = cells[k];
        if (c) {
          renderInline(cell, c.text);
          cell.dataset.offset = String(c.offset);
        }
        cell.style.textAlign = align[k] ?? "left";
        row.append(cell);
      }
    };
    const head = el("thead");
    const hr = el("tr");
    fill(hr, rows[0] ?? [], "th");
    head.append(hr);
    const body = el("tbody");
    for (const cells of rows.slice(2)) {
      const tr = el("tr");
      fill(tr, cells, "td");
      body.append(tr);
    }
    table.append(head, body);
    wrap.append(table);

    wrap.addEventListener("mousedown", (e) => {
      e.preventDefault();
      const target = e.target as HTMLElement;
      const link = target.closest<HTMLElement>("[data-link]");
      if (link) {
        view.state.facet(previewHooks).followLink?.(link.dataset.link!);
        return;
      }
      const cell = target.closest<HTMLElement>("[data-offset]");
      editAt(view, view.posAtDOM(wrap) + (cell ? Number(cell.dataset.offset) : 0));
    });
    return wrap;
  }
}

// ---------------------------------------------------------------------------------------
// Math blocks

class MathBlockWidget extends WidgetType {
  constructor(readonly source: string) { super(); }
  get tex() {
    return this.source.trim().replace(/^\$\$/, "").replace(/\$\$$/, "").trim();
  }
  get text() { return `⟦math: ${this.tex}⟧`; }
  eq(other: MathBlockWidget) { return other.source === this.source; }
  ignoreEvent() { return true; }
  toDOM(view: EditorView) {
    const box = el("div", "cm-lp-math-block");
    renderMath(box, this.tex, true);
    box.addEventListener("mousedown", (e) => {
      e.preventDefault();
      editAt(view, view.posAtDOM(box));
    });
    return box;
  }
}

// ---------------------------------------------------------------------------------------
// HTML blocks: drawn after the Rust sanitiser (host `html_sanitize`) has cleaned them,
// which keeps styling and formatting and removes scripts, handlers and the like. Until it
// answers the block is empty; if it cannot answer, the source shows as text. Links and
// forms never navigate the app away.

class HtmlBlockWidget extends WidgetType {
  constructor(readonly source: string) { super(); }
  get text() { return "⟦html⟧"; }
  eq(other: HtmlBlockWidget) { return other.source === this.source; }
  ignoreEvent() { return true; }
  toDOM(view: EditorView) {
    const box = el("div", "cm-lp-html-block");
    const sanitize = view.state.facet(previewHooks).sanitize;
    if (sanitize) {
      requestClean(sanitize, this.source, (html) => {
        if (html === null) box.textContent = this.source;
        else box.innerHTML = html;
        view.requestMeasure();
      });
    } else box.textContent = this.source;
    const follow = (link: HTMLAnchorElement) => {
      const href = link.getAttribute("href") ?? "";
      if (href && !href.startsWith("#") && !/^[a-z][a-z0-9+.-]*:/i.test(href)) {
        view.state.facet(previewHooks).followLink?.(decodeURIComponent(href));
      }
    };
    box.addEventListener("mousedown", (e) => {
      const target = e.target as Element;
      if (target.closest("summary, input, select, textarea, button")) return; // let them work
      e.preventDefault();
      const link = target.closest("a");
      if (link) follow(link);
      else editAt(view, view.posAtDOM(box));
    });
    box.addEventListener("click", (e) => {
      const link = (e.target as Element).closest("a");
      if (!link) return;
      e.preventDefault(); // keyboard activation of a link: never navigate the window
      if (e.detail === 0) follow(link);
    });
    box.addEventListener("submit", (e) => e.preventDefault());
    return box;
  }
}

// ---------------------------------------------------------------------------------------
// View blocks: a fenced block with the info word `view` holds a saved view ID or an
// inline spec (6.3). The editor's host draws its rows; the Markdown is never changed.
// Clicking the label shows the source.

/** Each drawn view block's disposer, by its DOM: one widget may be drawn more than once. */
const viewBlockDisposers = new WeakMap<HTMLElement, () => void>();

class ViewBlockWidget extends WidgetType {
  constructor(readonly ordinal: number, readonly body: string) { super(); }
  get text() { return `⟦view: ${this.body.trim()}⟧`; }
  eq(other: ViewBlockWidget) { return other.ordinal === this.ordinal && other.body === this.body; }
  ignoreEvent() { return true; }
  toDOM(view: EditorView) {
    const box = el("div", "cm-lp-view-block");
    const label = el("button", "cm-lp-view-block-label", "View");
    label.type = "button";
    label.title = "Edit the view block";
    label.addEventListener("click", () => editAt(view, view.posAtDOM(box)));
    const body = el("div", "cm-lp-view-block-content");
    box.append(label, body);
    const draw = view.state.facet(previewHooks).viewBlock;
    if (draw) viewBlockDisposers.set(box, draw(this.ordinal, this.body, body, () => view.requestMeasure()));
    else body.textContent = "Views are shown in an open note's editor.";
    return box;
  }
  destroy(dom: HTMLElement) {
    viewBlockDisposers.get(dom)?.();
    viewBlockDisposers.delete(dom);
  }
}
