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
        ? new PropertiesWidget(b.fm, source, typesKey(state, b.fm))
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
/** The declared types of a note's properties, as one string: a change redraws the panel. */
function typesKey(state: EditorState, fm: FrontMatter): string {
  const hooks = state.facet(previewHooks);
  return fm.properties.map((p) => hooks.propertyType?.(p.key) ?? "").join("|");
}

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

// Properties are a strip of facets under the title, one per property: its name in small
// capitals, then its value drawn for its type. Lists (multitext, tags, aliases) are chips
// with a field to add one; checkboxes toggle; dates and numbers use their own fields;
// text is edited where it stands. Types come from the vault's Obsidian settings
// (`.obsidian/types.json`), else from the value. Every edit rewrites only that
// property's lines.

type FacetType = "text" | "multitext" | "tags" | "aliases" | "number" | "checkbox" | "date" | "datetime" | "complex";

const DATE = /^\d{4}-\d{2}-\d{2}$/;
const DATETIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2})?$/;

function facetType(p: Property, declared: string | undefined): FacetType {
  if (p.kind === "complex") return "complex";
  switch (declared) {
    case "multitext": case "tags": case "aliases": case "number": case "checkbox": case "date": case "datetime": case "text":
      return declared;
  }
  if (p.kind === "list") return "multitext";
  if (p.kind === "bool") return "checkbox";
  if (p.kind === "number") return "number";
  if (p.kind === "text" && DATE.test(p.value)) return "date";
  if (p.kind === "text" && DATETIME.test(p.value)) return "datetime";
  return "text";
}

/** The list a property holds: its items, or its one text value. */
function itemsOf(p: Property): string[] {
  if (p.kind === "list") return p.items;
  return p.value.trim() ? [p.value] : [];
}

function asList(p: Property, items: string[]): Property {
  if (items.length === 0) return { ...p, kind: "empty", value: "", items: [] };
  return { ...p, kind: "list", value: "", items, flow: p.kind === "list" ? p.flow : false };
}

class PropertiesWidget extends WidgetType {
  constructor(readonly fm: FrontMatter, readonly source: string, readonly types: string) { super(); }
  get text() { return `⟦properties: ${this.fm.properties.map((p) => p.key).join(", ")}⟧`; }
  eq(other: PropertiesWidget) { return other.source === this.source && other.types === this.types; }
  ignoreEvent() { return true; }

  toDOM(view: EditorView) {
    const hooks = view.state.facet(previewHooks);
    const box = el("div", "cm-lp-properties");
    box.setAttribute("role", "group");
    box.setAttribute("aria-label", "Properties");

    const write = (p: Property, next: Property) => {
      if (view.state.readOnly) return;
      const text = writeProperty(next, view.state.lineBreak);
      if (text !== view.state.doc.sliceString(p.from, p.to)) view.dispatch({ changes: { from: p.from, to: p.to, insert: text } });
    };

    for (const p of this.fm.properties) {
      const type = facetType(p, hooks.propertyType?.(p.key));
      const facet = el("div", "cm-lp-facet");
      facet.dataset.type = type;
      const empty = p.kind === "empty" || (p.kind === "text" && !p.value.trim()) || (p.kind === "list" && p.items.length === 0);
      if (empty) facet.dataset.empty = "";
      facet.append(el("span", "cm-lp-facet-key", p.key));

      if (type === "complex") {
        const raw = el("button", "cm-lp-facet-raw", p.value.split("\n").slice(1).join(" ").trim() || "…");
        raw.title = "Edit as YAML";
        raw.addEventListener("click", () => editAt(view, p.to));
        facet.append(raw);
      } else if (type === "checkbox") {
        const check = el("input", "cm-lp-facet-check");
        check.type = "checkbox";
        check.checked = p.value === "true";
        check.setAttribute("aria-label", p.key);
        check.addEventListener("change", () => write(p, { ...p, kind: "bool", value: check.checked ? "true" : "false" }));
        facet.append(check);
      } else if (type === "multitext" || type === "tags" || type === "aliases") {
        const items = itemsOf(p);
        items.forEach((item, i) => {
          const chip = el("span", "cm-lp-chip");
          chip.append(el("span", "cm-lp-chip-text", type === "tags" ? `#${item.replace(/^#/, "")}` : item));
          const x = el("button", "cm-lp-chip-remove", "×");
          x.setAttribute("aria-label", `Remove ${item} from ${p.key}`);
          x.addEventListener("click", () => write(p, asList(p, items.filter((_, k) => k !== i))));
          chip.append(x);
          if (type === "tags") chip.addEventListener("click", (e) => {
            if (!(e.target as Element).closest("button")) hooks.openTag?.(`#${item.replace(/^#/, "")}`);
          });
          facet.append(chip);
        });
        const add = el("input", "cm-lp-facet-add");
        add.placeholder = items.length ? "+" : "Add";
        add.setAttribute("aria-label", `Add to ${p.key}`);
        add.size = Math.max(3, add.placeholder.length);
        const commit = () => {
          const more = add.value.split(",").map((v) => v.trim().replace(type === "tags" ? /^#/ : /^$/, "")).filter(Boolean);
          if (more.length) write(p, asList(p, [...items, ...more]));
          add.value = "";
        };
        add.addEventListener("input", () => { add.size = Math.max(3, add.value.length + 1); });
        add.addEventListener("keydown", (e) => {
          if (e.key === "Enter" || e.key === ",") {
            e.preventDefault();
            commit();
          } else if (e.key === "Backspace" && !add.value && items.length) {
            e.preventDefault();
            write(p, asList(p, items.slice(0, -1)));
          } else if (e.key === "Escape") {
            add.value = "";
            add.blur();
          }
        });
        add.addEventListener("blur", commit);
        facet.append(add);
      } else {
        const value = el("input", "cm-lp-facet-value");
        value.type = type === "number" ? "number" : type === "date" ? "date" : type === "datetime" ? "datetime-local" : "text";
        value.value = p.kind === "list" ? p.items.join(", ") : p.value;
        value.placeholder = "Empty";
        value.setAttribute("aria-label", p.key);
        if (value.type === "text") {
          value.size = Math.max(5, value.value.length + 1);
          value.addEventListener("input", () => { value.size = Math.max(5, value.value.length + 1); });
        }
        commitOnChange(value, () => {
          const v = value.value;
          if (!v.trim()) write(p, { ...p, kind: "empty", value: "", items: [] });
          else if (type === "number" && /^-?\d+(\.\d+)?$/.test(v.trim())) write(p, { ...p, kind: "number", value: v.trim(), items: [] });
          else write(p, withValue({ ...p, kind: p.kind === "list" ? "text" : p.kind }, v));
        });
        facet.append(value);
      }

      const remove = el("button", "cm-lp-facet-remove", "×");
      remove.title = `Remove ${p.key}`;
      remove.setAttribute("aria-label", `Remove the property ${p.key}`);
      remove.addEventListener("click", () => {
        if (view.state.readOnly) return;
        const doc = view.state.doc;
        const next = doc.lineAt(p.to).number + 1;
        view.dispatch({ changes: { from: p.from, to: next <= doc.lines ? doc.line(next).from : p.to } });
      });
      facet.append(remove);
      box.append(facet);
    }

    // A new property: type its name, Enter adds it.
    const add = el("input", "cm-lp-facet-new");
    add.placeholder = "+ Property";
    add.setAttribute("aria-label", "Add a property");
    add.size = 10;
    add.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        const name = add.value.trim().replace(/:$/, "");
        if (!name || view.state.readOnly) return;
        const at = this.fm.insertAt;
        const line = writeProperty({ key: name, kind: "empty", value: "", items: [], flow: false }, view.state.lineBreak);
        view.dispatch({ changes: { from: at, insert: line + view.state.lineBreak } });
      } else if (e.key === "Escape") {
        add.value = "";
        add.blur();
      }
    });
    const yaml = el("button", "cm-lp-facet-yaml", "YAML");
    yaml.title = "Edit the properties as YAML";
    yaml.addEventListener("click", () => editAt(view, this.fm.properties[0]?.from ?? this.fm.insertAt));
    box.append(add, yaml);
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
