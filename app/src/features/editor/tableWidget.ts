// A table drawn in the note, with its cells edited in place (REQ-EDT-23). The cell being edited
// holds an ordinary text box, as the inputs of a `view` block do; nothing here is contenteditable.
// The document is the only copy of the text: each input is written to it at once, and the box is
// read back from it after every change, whoever made it. What to write is worked out in
// tableEdit.ts.

import { type EditorState, type Extension, Prec } from "@codemirror/state";
import { EditorView, keymap, runScopeHandlers, WidgetType } from "@codemirror/view";
import { composing } from "../../ime";
import type { MenuItem } from "../file-tree/ContextMenu";
import { renderInline } from "./inlineRender";
import { previewHooks } from "./livePreview";
import {
  activeCell,
  type CellPlace,
  cellAt,
  type Change,
  deleteColumn,
  deleteRow,
  insertColumn,
  insertRow,
  lastRow,
  mergeText,
  placeOf,
  setActiveCell,
  shownText,
  splice,
  type Table,
  tableAt,
  widthOf,
  writeCell,
  writtenText,
} from "./tableEdit";
import { editAt, el } from "./widgetDom";
import "./tableWidget.css";

const isMac = /Mac|iPhone|iPad/.test(navigator.platform);

type Caret = number | "start" | "end";

/** Asks the app to open its menu with a cell's actions; handled where the menu is (commands.ts). */
export interface CellMenuRequest {
  x: number;
  y: number;
  items: MenuItem[];
  returnTo: HTMLElement;
}

/** The drawn table of each widget's DOM, and the one whose cell is being edited in each editor. */
const drawnTables = new WeakMap<HTMLElement, DrawnTable>();
const editingIn = new WeakMap<EditorView, DrawnTable>();

export class TableWidget extends WidgetType {
  private readonly rows: string[][];
  private readonly align: string[];
  /** Which of this table's cells is being edited. */
  private readonly active: CellPlace | null;

  constructor(state: EditorState, table: Table, readonly source: string) {
    super();
    this.rows = table.rows.map((row, r) =>
      Array.from({ length: widthOf(table, r) }, (_, c) => {
        const cell = row.cells[c];
        return cell ? shownText(state.sliceDoc(cell.from, cell.to)) : "";
      }));
    this.align = table.delimiter.cells.map((cell) => {
      const dashes = state.sliceDoc(cell.from, cell.to);
      return dashes.endsWith(":") ? (dashes.startsWith(":") ? "center" : "right") : "left";
    });
    const cell = state.field(activeCell, false);
    this.active = cell ? placeOf(table, cell) : null;
  }

  get text() { return `⟦table⟧`; }
  eq(other: TableWidget) { return other.source === this.source; }
  ignoreEvent() { return true; }

  toDOM(view: EditorView) {
    const table = new DrawnTable(view);
    table.draw(this.rows, this.align, null);
    return table.dom;
  }

  /** Keeps the DOM, and the text box in it, through edits. */
  updateDOM(dom: HTMLElement, view: EditorView) {
    const table = drawnTables.get(dom);
    const editing = editingIn.get(view);
    // CodeMirror may offer another table's DOM. A text box stays with the table it is in.
    if (!table || (editing && (editing === table) !== !!this.active)) return false;
    table.draw(this.rows, this.align, this.active);
    return true;
  }

  destroy(dom: HTMLElement) { drawnTables.get(dom)?.destroy(); }
}

function drawnTableAt(view: EditorView, from: number): DrawnTable | undefined {
  for (const dom of view.contentDOM.querySelectorAll<HTMLElement>(".cm-lp-table-wrap")) {
    const table = drawnTables.get(dom);
    if (table?.view === view && view.state.doc.lineAt(view.posAtDOM(dom)).from === view.state.doc.lineAt(from).from) return table;
  }
  return undefined;
}

/** Adds or removes `parent`'s children until there are `count`, with the one at `from` at `to`. */
function fit(parent: Element, count: number, from: number, to: number, make: () => Element) {
  for (; from < to; from++) parent.prepend(make());
  for (; from > to; from--) parent.firstElementChild!.remove();
  while (parent.children.length < count) parent.append(make());
  while (parent.children.length > count) parent.lastElementChild!.remove();
}

class DrawnTable {
  readonly dom = el("div", "cm-lp-table-wrap");
  private readonly head = el("thead");
  private readonly body = el("tbody");
  /** The Markdown each cell was last drawn from. */
  private readonly drawn = new WeakMap<Element, string>();
  /** The text box, its cell, and the text both held when they last agreed with the document. */
  private editing: { cell: HTMLElement; box: HTMLTextAreaElement; base: string } | null = null;
  /** An input method is at work in the box: nothing is written or read back until it is done. */
  private composing = false;
  /** Text was selected in the box when the mouse went down: the system's menu is for that text. */
  private selected = false;

  constructor(readonly view: EditorView) {
    drawnTables.set(this.dom, this);
    const table = el("table", "cm-lp-table-widget");
    table.append(this.head, this.body);
    const frame = el("div", "cm-lp-table-frame");
    frame.append(table, this.addButton("column"));
    this.dom.append(frame, this.addButton("row"));
    this.dom.addEventListener("mousedown", (event) => this.onMouseDown(event));
    this.dom.addEventListener("contextmenu", (event) => {
      // Selected text keeps the system's menu, which can copy it.
      if (!this.selected && this.openMenu(event.clientX, event.clientY)) event.preventDefault();
    });
  }

  draw(rows: string[][], align: string[], active: CellPlace | null) {
    const at = this.editing && active ? this.placeIn(this.editing.cell) : null;
    // The box is never moved in the page, which would take the focus and any composition from it.
    const keep = at && active && (at.row === 0) === (active.row === 0) ? { at, active } : null;
    if (this.editing && !keep) this.stop();
    const inBody = keep && keep.at.row > 0;
    const makeRow = () => el("tr");
    fit(this.head, 1, 0, 0, makeRow);
    fit(this.body, rows.length - 1, inBody ? keep.at.row - 1 : 0, inBody ? keep.active.row - 1 : 0, makeRow);
    rows.forEach((texts, r) => {
      const row = this.rowAt(r)!;
      const own = keep?.active.row === r;
      fit(row, texts.length, own ? keep.at.col : 0, own ? keep.active.col : 0, () => el(r === 0 ? "th" : "td"));
      texts.forEach((text, c) => {
        const cell = row.children[c] as HTMLElement;
        cell.style.textAlign = align[c] ?? "left";
        if (cell !== this.editing?.cell) this.drawCell(cell, text);
      });
    });
    this.readBack();
  }

  destroy() {
    const editing = this.editing;
    if (!editing) return;
    this.forget();
    // The editor is in the middle of an update. A composition cut short is still written.
    queueMicrotask(() => {
      if (!this.view.dom.isConnected) return;
      this.write(editing.box.value, editing.base, "input.type");
      if (document.activeElement === document.body) this.view.focus();
    });
  }

  private drawCell(cell: HTMLElement, text: string) {
    if (this.drawn.get(cell) === text) return;
    this.drawn.set(cell, text);
    cell.textContent = "";
    renderInline(cell, text);
  }

  private rowAt(row: number): Element | undefined {
    return row === 0 ? this.head.children[0] : this.body.children[row - 1];
  }

  private placeIn(cell: Element): CellPlace {
    const row = cell.parentElement!;
    return {
      row: row.parentElement === this.head ? 0 : [...this.body.children].indexOf(row) + 1,
      col: [...row.children].indexOf(cell),
    };
  }

  /** This table in the document as it is now. */
  private read(): Table | null {
    return tableAt(this.view.state, this.view.posAtDOM(this.dom));
  }

  // -------------------------------------------------------------------------------------
  // The text box

  /** Starts editing a cell. False when there is no such cell, or the note cannot be edited. */
  edit(place: CellPlace, caret: Caret): boolean {
    const { view } = this;
    if (view.state.readOnly) return false;
    editingIn.get(view)?.finish();
    const table = this.read();
    const at = table && cellAt(table, place);
    const cell = this.rowAt(place.row)?.children[place.col] as HTMLElement | undefined;
    if (!at || !cell) return false;
    view.dispatch({ effects: setActiveCell.of(at) });

    const box = el("textarea");
    box.rows = box.cols = 1; // its size comes from the text (tableWidget.css)
    box.spellcheck = true;
    box.setAttribute("autocorrect", "off");
    box.setAttribute("autocapitalize", "off");
    const column = (place.row > 0 && this.head.children[0]?.children[place.col]?.textContent?.trim()) || `Column ${place.col + 1}`;
    box.setAttribute("aria-label", place.row === 0 ? `${column}, heading` : `${column}, row ${place.row}`);
    box.addEventListener("beforeinput", (event) => { if (view.state.readOnly) event.preventDefault(); });
    box.addEventListener("input", (event) => this.onInput(event as InputEvent));
    box.addEventListener("compositionstart", () => { this.composing = true; });
    box.addEventListener("compositionend", () => this.writeBox("input.type.compose"));
    box.addEventListener("keydown", (event) => this.onKeyDown(event));
    box.addEventListener("blur", (event) => this.onBlur(box, event.relatedTarget));

    const holder = el("div", "cm-lp-table-box");
    holder.append(box);
    cell.replaceChildren(holder);
    cell.classList.add("cm-lp-table-editing");
    this.drawn.delete(cell);
    this.editing = { cell, box, base: "" };
    editingIn.set(view, this);
    this.readBack();
    box.focus({ preventScroll: true });
    const offset = caret === "start" ? 0 : caret === "end" ? box.value.length : caret;
    box.setSelectionRange(offset, offset);
    cell.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    view.requestMeasure();
    return true;
  }

  /** Writes what is not written yet, such as a composition cut short, and ends editing. */
  private finish() {
    this.writeBox("input.type");
    this.stop();
  }

  /** Draws the cell again in place of its box. The focus goes where the caller puts it. */
  private stop() {
    const editing = this.editing;
    if (!editing) return;
    this.forget();
    editing.cell.classList.remove("cm-lp-table-editing");
    this.drawCell(editing.cell, editing.base.trim());
    this.view.requestMeasure();
  }

  private forget() {
    this.editing = null;
    this.composing = false;
    if (editingIn.get(this.view) === this) editingIn.delete(this.view);
  }

  /** Makes the box show what the document has, with the caret kept beside the same text. */
  private readBack() {
    if (!this.editing) return;
    const { box } = this.editing;
    const cell = this.view.state.field(activeCell);
    if (!cell || this.composing) return;
    const text = shownText(this.view.state.sliceDoc(cell.from, cell.to));
    const change = splice(box.value, text);
    if (change) {
      const moved = (at: number) => at <= change.from ? at
        : at < change.to ? change.from + change.insert.length
          : at + change.insert.length - (change.to - change.from);
      const [start, end] = [moved(box.selectionStart), moved(box.selectionEnd)];
      box.value = text;
      if (document.activeElement === box) box.setSelectionRange(start, end);
    }
    this.editing.base = text;
    this.grow();
  }

  /** The box is as large as its text, which its holder draws unseen behind it. */
  private grow() {
    const { box } = this.editing!;
    box.parentElement!.dataset.text = box.value;
  }

  private onInput(event: InputEvent) {
    this.composing = event.isComposing;
    if (event.isComposing) return this.grow();
    const type = event.inputType ?? "";
    this.writeBox(type.startsWith("delete") ? "delete" : type === "insertFromPaste" ? "input.paste" : "input.type");
  }

  private writeBox(userEvent: string) {
    this.composing = false;
    if (!this.editing) return;
    const { box, base } = this.editing;
    this.write(box.value, base, userEvent);
    this.readBack();
  }

  /** Writes what was typed into the cell, wherever it is by now. A line break ends a row, so a
   *  pasted one becomes a space. */
  private write(value: string, base: string, userEvent: string) {
    const { state } = this.view;
    const cell = state.field(activeCell);
    const table = cell && tableAt(state, cell.from);
    if (!table || state.readOnly || value === base) return;
    const now = shownText(state.sliceDoc(cell.from, cell.to));
    const typed = value.replace(/\r\n?|\n/g, " ");
    const edit = writeCell(state.doc, table, cell, writtenText(now === base ? typed : mergeText(base, typed, now)));
    if (!edit) return;
    this.view.dispatch({ changes: edit.change, effects: setActiveCell.of(edit.cell), userEvent });
    // An embed may refuse a change (REQ-EDT-11). Then the cell is where it was.
    if (this.view.state.doc === state.doc) this.view.dispatch({ effects: setActiveCell.of(cell) });
  }

  private onBlur(box: HTMLTextAreaElement, to: EventTarget | null) {
    const menu = to instanceof Element ? to.closest("[role=menu]") : null;
    // Later, because the editor may be the one removing the box, in the middle of an update.
    queueMicrotask(() => {
      const left = () => this.editing?.box === box && document.activeElement !== box;
      if (!left()) return; // also when only the window lost the focus
      const done = () => {
        this.finish();
        this.view.dispatch({ effects: setActiveCell.of(null) });
      };
      if (!menu) return done();
      // The cell's menu gives the focus back, unless a click somewhere else closes it.
      const away = (event: MouseEvent) => {
        if (menu.contains(event.target as Node)) return;
        window.removeEventListener("mousedown", away, true);
        if (left() && event.target !== box) done();
      };
      window.addEventListener("mousedown", away, true);
      box.addEventListener("focus", () => window.removeEventListener("mousedown", away, true), { once: true });
    });
  }

  // -------------------------------------------------------------------------------------
  // Keys

  private onKeyDown(event: KeyboardEvent) {
    if (composing(event) || !this.editing) return;
    const { view } = this;
    const { box, cell } = this.editing;
    if ((isMac ? event.metaKey : event.ctrlKey) && /^[zysf]$/i.test(event.key)) {
      // The note's own undo, save and find. The box's undo would know nothing of the note.
      event.preventDefault();
      const from = view.posAtDOM(this.dom);
      const { row, col } = this.placeIn(cell);
      runScopeHandlers(view, event, "editor");
      // The undone step may have been this very row or column.
      if (/^[zy]$/i.test(event.key) && !editingIn.get(view)) {
        const table = tableAt(view.state, from);
        if (table) drawnTableAt(view, from)?.edit({ row: Math.min(row, table.rows.length - 1), col: Math.min(col, table.columns - 1) }, "end");
      }
      return;
    }
    if (event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey)) {
      const { left, bottom } = box.getBoundingClientRect();
      // Claimed, so the webview does not send a "contextmenu" for the same key.
      if (this.openMenu(left, bottom)) event.preventDefault();
      return;
    }
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const caret = box.selectionStart === box.selectionEnd && !event.shiftKey ? box.selectionStart : -1;
    // In a cell of one line, Up and Down have nowhere to go inside it.
    const oneLine = !(box.clientHeight >= 2 * parseFloat(getComputedStyle(box).lineHeight));
    const atStart = caret === 0;
    const atEnd = caret === box.value.length;
    // WebKitGTK gives Shift+Tab no name, and unhandled it leaves the table for the note's text.
    switch (event.key === "Unidentified" ? event.code : event.key) {
      case "Tab": this.step(event.shiftKey ? -1 : 1, true); break;
      case "Enter": this.goDown(); break;
      case "Escape":
        // A note that is only a table has no other line: there the table opens as text.
        if (!this.leave(1) && !this.leave(-1)) this.editMarkdown();
        break;
      case "ArrowLeft": if (!atStart) return; this.step(-1); break;
      case "ArrowRight": if (!atEnd) return; this.step(1); break;
      case "ArrowUp": if (caret < 0 || !(oneLine || atStart)) return; this.goUp(); break;
      case "ArrowDown": if (caret < 0 || !(oneLine || atEnd)) return; this.goDown(); break;
      default: return;
    }
    event.preventDefault();
  }

  /** To the cell before or after this one; with `grow`, past the last cell is a new row. */
  private step(by: 1 | -1, grow = false) {
    const table = this.read();
    if (!table || !this.editing) return;
    const { row, col } = this.placeIn(this.editing.cell);
    if (col + by >= 0 && col + by < widthOf(table, row)) this.edit({ row, col: col + by }, by > 0 && !grow ? "start" : "end");
    else if (row + by >= 0 && row + by < table.rows.length) {
      this.edit({ row: row + by, col: by > 0 ? 0 : widthOf(table, row + by) - 1 }, by > 0 && !grow ? "start" : "end");
    } else if (by > 0 && grow) this.addRow(row);
    else this.leave(by);
  }

  private goUp() {
    const { row, col } = this.placeIn(this.editing!.cell);
    if (row === 0) this.leave(-1);
    else this.edit({ row: row - 1, col: Math.min(col, this.rowAt(row - 1)!.children.length - 1) }, "end");
  }

  private goDown() {
    const { row, col } = this.placeIn(this.editing!.cell);
    const below = this.rowAt(row + 1);
    if (below) this.edit({ row: row + 1, col: Math.min(col, below.children.length - 1) }, "end");
    else this.leave(1);
  }

  /** Puts the cursor on the line after or before the table. False when there is no such line. */
  private leave(by: 1 | -1): boolean {
    const { doc } = this.view.state;
    const table = this.read();
    if (!table) return false;
    const line = by > 0 ? doc.lineAt(table.to).number + 1 : doc.lineAt(table.from).number - 1;
    if (line < 1 || line > doc.lines) return false;
    editAt(this.view, by > 0 ? doc.line(line).from : doc.line(line).to);
    return true;
  }

  private editMarkdown() {
    const cell = this.view.state.field(activeCell);
    if (cell) editAt(this.view, cell.from);
  }

  // -------------------------------------------------------------------------------------
  // Rows and columns

  /** Applies a change to the table's shape as one step to undo, then edits the cell at `place`. */
  private reshape(changes: readonly Change[], place: CellPlace) {
    const { view } = this;
    if (!changes.length || view.state.readOnly) return;
    const from = view.posAtDOM(this.dom);
    this.stop();
    view.dispatch({ changes, userEvent: "input.table" });
    drawnTableAt(view, from)?.edit(place, "end");
  }

  private addRow(after: number) {
    const table = this.read();
    if (table) this.reshape(insertRow(table, after), { row: after + 1, col: 0 });
  }

  private addColumn(at: number, row = 0) {
    const table = this.read();
    if (table) this.reshape(insertColumn(table, at), { row, col: at });
  }

  private addButton(kind: "row" | "column") {
    const button = el("button", `cm-lp-table-add cm-lp-table-add-${kind}`, "+");
    button.type = "button";
    button.title = `Add a ${kind}`;
    button.setAttribute("aria-label", button.title);
    button.addEventListener("click", () => {
      const table = this.read();
      if (!table) return;
      if (kind === "row") this.addRow(lastRow(table, this.view.state));
      else this.addColumn(table.columns);
    });
    return button;
  }

  private openMenu(x: number, y: number): boolean {
    const table = this.read();
    if (!this.editing || !table || this.view.state.readOnly) return false;
    const { row, col } = this.placeIn(this.editing.cell);
    const inTable = col < table.columns; // not text past the header's last column
    const items: (MenuItem | false)[] = [
      row > 0 && { label: "Insert row above", run: () => this.addRow(row - 1) },
      { label: "Insert row below", run: () => this.addRow(row) },
      inTable && { label: "Insert column left", run: () => this.addColumn(col, row) },
      inTable && { label: "Insert column right", run: () => this.addColumn(col + 1, row) },
      { label: "Edit as Markdown", run: () => this.editMarkdown(), separated: true },
      row > 0 && {
        label: "Delete row",
        danger: true,
        run: () => this.reshape(deleteRow(this.read()!, row), { row: Math.min(row, table.rows.length - 2), col: Math.min(col, table.columns - 1) }),
      },
      inTable && table.columns > 1 && {
        label: "Delete column",
        danger: true,
        run: () => this.reshape(deleteColumn(this.view.state.doc, this.read()!, col), { row, col: Math.min(col, table.columns - 2) }),
      },
    ];
    this.dom.dispatchEvent(new CustomEvent<CellMenuRequest>("editor:cell-menu", {
      bubbles: true,
      detail: { x, y, items: items.filter((item) => item !== false), returnTo: this.editing.box },
    }));
    return true;
  }

  // -------------------------------------------------------------------------------------
  // The mouse

  private onMouseDown(event: MouseEvent) {
    const target = event.target as HTMLElement;
    const box = this.editing?.box;
    this.selected = !!box && target === box && box.selectionStart !== box.selectionEnd;
    if (target.closest("button, textarea")) return; // theirs
    const { view } = this;
    event.preventDefault();
    if (event.button !== 2) {
      const link = target.closest<HTMLElement>("[data-link]");
      const { followLink, openTag } = view.state.facet(previewHooks);
      if (link) return followLink?.(link.dataset.link!);
      const tag = target.closest(".cm-lp-tag");
      if (tag && openTag) return openTag(tag.textContent!);
    }
    const cell = target.closest<HTMLElement>("th, td") ?? this.cellBeside(event.clientY);
    const place = this.placeIn(cell);
    if (this.edit(place, this.caretAt(cell, event)) || event.button === 2) return;
    // A note that cannot be edited shows the table's Markdown, as it does for the rest of its text.
    const table = this.read();
    const at = table && cellAt(table, place);
    if (at) editAt(view, at.from);
  }

  /** The last cell of the row at this height, for a click beside the table. */
  private cellBeside(y: number): HTMLElement {
    const rows = [this.head.children[0]!, ...this.body.children];
    const row = rows.find((each) => y <= each.getBoundingClientRect().bottom) ?? rows.at(-1)!;
    return row.lastElementChild as HTMLElement;
  }

  /** Where in the cell's Markdown a click lands: exact when the cell is plain text, else its end. */
  private caretAt(cell: HTMLElement, event: MouseEvent): Caret {
    const only = cell.childNodes.length === 1 ? cell.firstChild : null;
    const range = document.caretRangeFromPoint?.(event.clientX, event.clientY);
    return only instanceof window.Text && range?.startContainer === only ? range.startOffset : "end";
  }
}

// ---------------------------------------------------------------------------------------
// Into a table from the text around it

/** Moves from the text into a drawn table's cells when an arrow key would go into or over it. */
function enter(forward: boolean, move: (view: EditorView) => number) {
  return (view: EditorView): boolean => {
    const { state } = view;
    const { main } = state.selection;
    if (!main.empty || state.selection.ranges.length > 1 || state.readOnly) return false;
    const target = move(view);
    const line = state.doc.lineAt(main.head);
    if (forward ? target <= line.to : target >= line.from) return false;
    const table = tableAt(state, forward ? line.to + 1 : line.from - 1);
    if (!table || (table.from <= line.to && table.to >= line.from)) return false;
    const place = forward ? { row: 0, col: 0 } : { row: table.rows.length - 1, col: 0 };
    return drawnTableAt(view, table.from)?.edit(place, forward ? "start" : "end") ?? false;
  };
}

const vertically = (forward: boolean) => enter(forward, (view) => view.moveVertically(view.state.selection.main, forward).head);
const byCharacter = (forward: boolean) => enter(forward, (view) => view.moveByChar(view.state.selection.main, forward).head);

export function tableEditing(): Extension {
  return [
    activeCell,
    Prec.high(keymap.of([
      { key: "ArrowDown", run: vertically(true) },
      { key: "ArrowUp", run: vertically(false) },
      { key: "ArrowRight", run: byCharacter(true) },
      { key: "ArrowLeft", run: byCharacter(false) },
    ])),
  ];
}
