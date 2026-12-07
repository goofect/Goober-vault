// Live preview blocks that replace whole lines: the properties panel (front matter),
// tables and $$math$$ blocks. They show their Markdown while the cursor is in them
// (tables and math: in or right against them; properties: on a YAML line, which the
// panel's "Edit as YAML" gives), and are drawn otherwise.
//
// Block decorations that cover line breaks must come from a state field, not a view
// plugin, which is why these are separate from livePreview.ts.

import { syntaxTree } from "@codemirror/language";
import { type EditorState, type Extension, type Range, StateField, type Transaction } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, WidgetType } from "@codemirror/view";
import { renderInline } from "./inlineRender";
import { focusChanged, previewHooks, revealingSelection, type Span, touches } from "./livePreview";
import { requestClean } from "./sanitize";
import { renderMath } from "./math";
import { type FrontMatter, type Property, readFrontMatter, withValue, writeProperty } from "./properties";

type Block =
  | { kind: "properties"; from: number; to: number; fm: FrontMatter; firstLineEnd: number }
  | { kind: "table" | "math" | "html"; from: number; to: number };

function findBlocks(state: EditorState): Block[] {
  const doc = state.doc;
  const blocks: Block[] = [];
  const fm = readFrontMatter(doc);
  if (fm) blocks.push({ kind: "properties", from: 0, to: fm.end, fm, firstLineEnd: doc.line(1).to });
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
    if (tr.docChanged || syntaxTree(tr.startState) !== syntaxTree(tr.state)) {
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
    box.append(el("div", "cm-lp-properties-title", "Properties"));

    const write = (p: Property, next: Property) => {
      if (view.state.readOnly) return;
      view.dispatch({ changes: { from: p.from, to: p.to, insert: writeProperty(next, view.state.lineBreak) } });
    };

    for (const p of this.fm.properties) {
      const row = el("div", "cm-lp-prop");
      if (p.kind === "complex") {
        row.append(el("span", "cm-lp-prop-key", p.key), el("span", "cm-lp-prop-complex", p.value));
        const edit = el("button", "cm-lp-prop-action", "Edit");
        edit.addEventListener("click", () => editAt(view, p.to));
        row.append(edit);
        box.append(row);
        continue;
      }

      const key = el("input", "cm-lp-prop-key");
      key.value = p.key;
      key.setAttribute("aria-label", "Property name");
      commitOnChange(key, () => {
        const name = key.value.trim();
        if (!name || name === p.key) key.value = p.key;
        else write(p, { ...p, key: name });
      });
      row.append(key);

      if (p.kind === "bool") {
        const box = el("input", "cm-lp-prop-check");
        box.type = "checkbox";
        box.checked = p.value === "true";
        box.setAttribute("aria-label", p.key);
        box.addEventListener("change", () => write(p, { ...p, value: box.checked ? "true" : "false" }));
        row.append(box);
      } else {
        const value = el("input", "cm-lp-prop-value");
        value.value = p.kind === "list" ? p.items.join(", ") : p.value;
        value.placeholder = p.kind === "list" ? "Values, separated by commas" : "Empty";
        value.setAttribute("aria-label", p.key);
        if (p.kind === "list") value.dataset.kind = "list";
        commitOnChange(value, () => {
          const next = withValue(p, value.value);
          const before = writeProperty(p, "\n");
          if (writeProperty(next, "\n") !== before) write(p, next);
        });
        row.append(value);
      }

      const remove = el("button", "cm-lp-prop-action", "Remove");
      remove.setAttribute("aria-label", `Remove ${p.key}`);
      remove.addEventListener("click", () => {
        if (view.state.readOnly) return;
        const doc = view.state.doc;
        const next = doc.lineAt(p.to).number + 1;
        view.dispatch({ changes: { from: p.from, to: next <= doc.lines ? doc.line(next).from : p.to } });
      });
      row.append(remove);
      box.append(row);
    }

    const actions = el("div", "cm-lp-properties-actions");
    const add = el("button", "cm-lp-prop-action", "Add property");
    add.addEventListener("click", () => {
      if (view.state.readOnly) return;
      const at = this.fm.insertAt;
      view.dispatch({ changes: { from: at, insert: view.state.lineBreak }, selection: { anchor: at } });
      view.focus();
    });
    const yaml = el("button", "cm-lp-prop-action", "Edit as YAML");
    yaml.addEventListener("click", () => editAt(view, this.fm.properties[0]?.from ?? this.fm.insertAt));
    actions.append(add, yaml);
    box.append(actions);
    return box;
  }
}

/** Commits a field when it loses focus or on Enter; Escape puts the old value back. */
function commitOnChange(input: HTMLInputElement, commit: () => void) {
  const original = input.value;
  input.addEventListener("change", commit);
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      input.blur();
    } else if (e.key === "Escape") {
      e.preventDefault();
      input.value = original;
      input.blur();
    }
  });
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
