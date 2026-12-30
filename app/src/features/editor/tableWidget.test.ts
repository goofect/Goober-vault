// @vitest-environment jsdom
import { history, redo, undo } from "@codemirror/commands";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorSelection, EditorState, type Extension } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { MenuItem } from "../file-tree/ContextMenu";
import { blockPreview } from "./blocks";
import { focusEffect, livePreview, previewHooks, type PreviewHooks } from "./livePreview";
import { obsidianMarkdown } from "./markdownSyntax";
import type { CellMenuRequest } from "./tableWidget";

const DOC = "Before\n\n| Item | Status |\n| :--- | -----: |\n| [[Alpha]] | open |\n| Beta |\n\nAfter\n";

let open: EditorView[] = [];
afterEach(() => {
  for (const view of open) { view.dom.parentElement?.remove(); view.destroy(); }
  open = [];
});

function show(doc = DOC, extra: Extension = [], hooks: PreviewHooks = {}): EditorView {
  const parent = document.createElement("div");
  document.body.append(parent);
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc,
      extensions: [
        markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
        previewHooks.of(hooks),
        history(),
        keymap.of([{ key: "Mod-z", run: undo }, { key: "Mod-Shift-z", run: redo }]),
        extra,
        livePreview(),
        blockPreview(),
      ],
    }),
  });
  ensureSyntaxTree(view.state, doc.length, 5000);
  view.dispatch({});
  open.push(view);
  return view;
}

const text = (view: EditorView) => view.state.doc.toString();
const wrap = (view: EditorView) => view.dom.querySelector<HTMLElement>(".cm-lp-table-wrap")!;
const rows = (view: EditorView) => [...wrap(view).querySelectorAll("tr")].map((row) => [...row.children] as HTMLElement[]);
const box = (view: EditorView) => view.dom.querySelector<HTMLTextAreaElement>("textarea")!;
/** The row and column being edited. */
function at(view: EditorView) {
  const row = rows(view).findIndex((cells) => cells.some((cell) => cell.contains(box(view))));
  return row < 0 ? null : [row, rows(view)[row]!.findIndex((cell) => cell.contains(box(view)))];
}
const mouse = (target: Element, type = "mousedown", init: MouseEventInit = {}) => {
  const event = new MouseEvent(type, { bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(event);
  return event;
};
const click = (view: EditorView, row: number, col: number) => mouse(rows(view)[row]![col]!);
function key(target: Element, name: string, init: KeyboardEventInit = {}) {
  const event = new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(event);
  return event;
}
/** Types into the box as the browser would: at the caret, then an input event. */
function type(view: EditorView, inserted: string, init: InputEventInit = {}) {
  for (const char of init.isComposing || inserted.includes("\n") ? [inserted] : inserted) {
    box(view).setRangeText(char, box(view).selectionStart, box(view).selectionEnd, "end");
    box(view).dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: char, ...init }));
  }
}

describe("a click on a cell", () => {
  it("opens that cell for typing and leaves the table and the other cells drawn", () => {
    const view = show();
    const before = rows(view).map((cells) => cells.map((cell) => cell.innerHTML));
    expect(click(view, 1, 1).defaultPrevented).toBe(true);
    expect(at(view)).toEqual([1, 1]);
    expect(box(view).value).toBe("open");
    expect(document.activeElement).toBe(box(view));
    expect(box(view).getAttribute("aria-label")).toBe("Status, row 1");
    rows(view).forEach((cells, r) => cells.forEach((cell, c) => {
      if (r !== 1 || c !== 1) expect(cell.innerHTML).toBe(before[r]![c]);
    }));
    expect(text(view)).toBe(DOC);
  });

  it("shows the cell's Markdown, with an escaped bar as a bar", () => {
    const view = show("| a |\n| - |\n| **x** [[Alpha\\|y]] |");
    click(view, 1, 0);
    expect(box(view).value).toBe("**x** [[Alpha|y]]");
  });

  it("still follows a link and opens a tag", () => {
    const followLink = vi.fn();
    const openTag = vi.fn();
    const view = show("| a |\n| - |\n| [[Alpha]] #one |", [], { followLink, openTag });
    mouse(wrap(view).querySelector("[data-link]")!);
    mouse(wrap(view).querySelector(".cm-lp-tag")!);
    expect([followLink.mock.calls, openTag.mock.calls]).toEqual([[["Alpha"]], [["#one"]]]);
    expect(box(view)).toBeNull();
  });

  it("does not open a cell of a note that cannot be edited", () => {
    const view = show(DOC, EditorState.readOnly.of(true));
    const asked = vi.fn();
    view.dom.addEventListener("editor:cell-menu", asked);
    click(view, 1, 1);
    mouse(rows(view)[1]![1]!, "mousedown", { button: 2 });
    expect(mouse(rows(view)[1]![1]!, "contextmenu").defaultPrevented).toBe(false);
    for (const button of wrap(view).querySelectorAll("button")) button.click();
    expect(box(view)).toBeNull();
    expect(asked).not.toHaveBeenCalled();
    expect(text(view)).toBe(DOC);
  });
});

describe("typing in a cell", () => {
  it("is in the document at once, in the same box, and only in that cell", () => {
    const view = show();
    click(view, 1, 1);
    const first = box(view);
    type(view, "ed | x");
    expect(text(view)).toBe(DOC.replace("open", "opened \\| x"));
    expect(box(view)).toBe(first);
    expect(document.activeElement).toBe(first);
    expect(first.value).toBe("opened | x");
  });

  it("keeps the spaces of a sentence being typed, and makes a pasted line break a space", () => {
    const view = show();
    click(view, 1, 1);
    type(view, " to ");
    expect(box(view).value).toBe("open to ");
    type(view, "one\ntwo", { inputType: "insertFromPaste" });
    expect(box(view).value).toBe("open to one two");
    expect(text(view)).toBe(DOC.replace("open", "open to one two"));
  });

  it("adds a missing cell when it gets text", () => {
    const view = show();
    click(view, 2, 1);
    expect(box(view).value).toBe("");
    expect(text(view)).toBe(DOC);
    type(view, "new");
    expect(text(view)).toBe(DOC.replace("| Beta |", "| Beta | new |"));
  });

  it("waits for an input method to finish, then writes once", () => {
    const view = show();
    click(view, 1, 1);
    const dispatched = vi.spyOn(view, "dispatch");
    box(view).dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
    type(view, "に", { isComposing: true });
    box(view).setSelectionRange(4, 5);
    type(view, "日本", { isComposing: true });
    expect(dispatched).not.toHaveBeenCalled();
    key(box(view), "Enter", { isComposing: true });
    expect(at(view)).toEqual([1, 1]);
    box(view).dispatchEvent(new CompositionEvent("compositionend", { bubbles: true, data: "日本" }));
    expect(text(view)).toBe(DOC.replace("open", "open日本"));
    expect(dispatched).toHaveBeenCalledOnce();
  });

  it("keeps a composition cut short by a click on another cell", () => {
    const view = show();
    click(view, 1, 1);
    box(view).dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
    type(view, "日", { isComposing: true });
    click(view, 0, 0);
    expect(text(view)).toBe(DOC.replace("open", "open日"));
    expect(at(view)).toEqual([0, 0]);
  });

  it("undoes and redoes in the note, with typing as one step", () => {
    const view = show();
    click(view, 1, 1);
    type(view, "ed");
    expect(key(box(view), "z", { ctrlKey: true }).defaultPrevented).toBe(true);
    expect(text(view)).toBe(DOC);
    expect(box(view).value).toBe("open");
    key(box(view), "z", { ctrlKey: true, shiftKey: true });
    expect(text(view)).toBe(DOC.replace("open", "opened"));
    expect(box(view).value).toBe("opened");
  });

  it("shows what is in the document when the change was refused", () => {
    const view = show(DOC, EditorState.changeFilter.of(() => false));
    click(view, 1, 1);
    type(view, "x");
    expect(text(view)).toBe(DOC);
    expect(box(view).value).toBe("open");
  });
});

describe("changes made elsewhere while a cell is edited", () => {
  const change = (view: EditorView, from: string, to: string) => {
    const start = text(view).indexOf(from);
    view.dispatch({ changes: { from: start, to: start + from.length, insert: to } });
  };

  it("keep the box, and the next key goes to the same cell", () => {
    const view = show();
    click(view, 1, 1);
    const first = box(view);
    change(view, "Before", "Before this");
    change(view, "| [[Alpha]]", "| Gamma | x |\n| [[Alpha]]");
    expect(box(view)).toBe(first);
    expect(document.activeElement).toBe(first);
    expect(at(view)).toEqual([2, 1]);
    type(view, "ed");
    expect(text(view)).toContain("| Gamma | x |\n| [[Alpha]] | opened |\n");
  });

  it("show in the box when they are in its cell, and join what is being composed there", () => {
    const view = show();
    click(view, 1, 1);
    change(view, "open", "re-open");
    expect(box(view).value).toBe("re-open");
    expect(box(view).selectionStart).toBe(7);
    box(view).dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
    type(view, "日", { isComposing: true });
    change(view, "re-open", "now re-open");
    box(view).dispatchEvent(new CompositionEvent("compositionend", { bubbles: true }));
    expect(text(view)).toBe(DOC.replace("open", "now re-open日"));
    expect(box(view).value).toBe("now re-open日");
  });

  it("end the editing when the cell is gone, and write nothing", async () => {
    const view = show();
    click(view, 1, 1);
    const old = box(view);
    const next = DOC.replace("| [[Alpha]] | open |\n", "");
    view.dispatch({ changes: { from: 0, to: DOC.length, insert: next } });
    expect(box(view)).toBeNull();
    old.value = "stale";
    old.dispatchEvent(new InputEvent("input", { bubbles: true }));
    await Promise.resolve();
    expect(text(view)).toBe(next);
  });

  it("leave a box in its own table when two tables change at once", () => {
    const two = "| a |\n| - |\n| 1 |\n\n| b |\n| - |\n| 2 |\n";
    const view = show(two);
    const second = [...view.dom.querySelectorAll<HTMLElement>(".cm-lp-table-wrap")][1]!;
    mouse(second.querySelector("td")!);
    const first = box(view);
    view.dispatch({ changes: [{ from: two.indexOf("1"), insert: "x" }, { from: two.indexOf("2"), insert: "y" }] });
    expect(box(view)).toBe(first);
    expect(first.value).toBe("y2");
    type(view, "!");
    expect(text(view)).toBe(two.replace("1", "x1").replace("2", "y2!"));
  });
});

describe("keys in a cell", () => {
  it("Tab and Shift+Tab go through the cells, and Tab in the last one adds a row", () => {
    const view = show();
    click(view, 0, 1);
    key(box(view), "Tab");
    expect(at(view)).toEqual([1, 0]);
    key(box(view), "Tab", { shiftKey: true });
    expect(at(view)).toEqual([0, 1]);
    click(view, 2, 1);
    key(box(view), "Tab");
    expect(at(view)).toEqual([3, 0]);
    expect(text(view)).toBe(DOC.replace("| Beta |", "| Beta |\n|  |  |"));
    type(view, "x");
    expect(text(view)).toBe(DOC.replace("| Beta |", "| Beta |\n| x |  |"));
  });

  it("Shift+Tab stays in the table where the web view gives the key no name", () => {
    const view = show();
    click(view, 1, 1);
    expect(key(box(view), "Unidentified", { code: "Tab", shiftKey: true }).defaultPrevented).toBe(true);
    expect(at(view)).toEqual([1, 0]);
  });

  it("undoing a new row goes back to a cell that exists", () => {
    const view = show();
    click(view, 2, 1);
    key(box(view), "Tab");
    key(box(view), "z", { ctrlKey: true });
    expect(text(view)).toBe(DOC);
    expect(at(view)).toEqual([2, 0]);
    expect(document.activeElement).toBe(box(view));
  });

  it("Enter goes down, and from the last row to the text after the table", () => {
    const view = show();
    click(view, 1, 1);
    key(box(view), "Enter");
    expect(at(view)).toEqual([2, 1]);
    key(box(view), "Enter");
    expect(view.hasFocus).toBe(true);
    expect(view.state.selection.main.head).toBe(DOC.indexOf("\nAfter"));
    expect(text(view)).toBe(DOC);
  });

  it("Escape goes to the text and leaves the table drawn", async () => {
    const view = show();
    click(view, 1, 1);
    key(box(view), "Escape");
    view.dispatch({ effects: focusEffect(true) });
    await Promise.resolve();
    expect(view.hasFocus).toBe(true);
    expect(wrap(view)).not.toBeNull();
    expect(box(view)).toBeNull();
    expect(rows(view)[1]![1]!.textContent).toBe("open");
  });

  it("Escape opens the Markdown of a note that is only a table", () => {
    const view = show("| a |\n| - |\n| 1 |");
    click(view, 1, 0);
    key(box(view), "Escape");
    view.dispatch({ effects: focusEffect(true) });
    expect(view.hasFocus).toBe(true);
    expect(wrap(view)).toBeNull();
  });

  it("arrows leave a cell only at its edge", () => {
    const view = show();
    click(view, 1, 1);
    box(view).setSelectionRange(2, 2);
    expect(key(box(view), "ArrowLeft").defaultPrevented).toBe(false);
    box(view).setSelectionRange(0, 0);
    key(box(view), "ArrowLeft");
    expect(at(view)).toEqual([1, 0]);
    key(box(view), "ArrowRight");
    expect(at(view)).toEqual([1, 1]);
    key(box(view), "ArrowUp");
    expect(at(view)).toEqual([0, 1]);
    key(box(view), "ArrowUp");
    expect(view.state.selection.main.head).toBe(DOC.indexOf("\n| Item"));
  });

  it("arrows in the text go into a table's cells and out of the other side", () => {
    const view = show();
    const put = (pos: number) => view.dispatch({ selection: EditorSelection.cursor(pos) });
    view.focus();
    put(DOC.indexOf("\n| Item"));
    key(view.contentDOM, "ArrowRight");
    expect(at(view)).toEqual([0, 0]);
    view.focus();
    put(DOC.indexOf("\nAfter"));
    key(view.contentDOM, "ArrowLeft");
    expect(at(view)).toEqual([2, 0]);
    expect(text(view)).toBe(DOC);
  });
});

describe("rows and columns", () => {
  const menuOf = (view: EditorView, row: number, col: number): MenuItem[] => {
    let request: CellMenuRequest | undefined;
    const ask = (event: Event) => { request = (event as CustomEvent<CellMenuRequest>).detail; };
    window.addEventListener("editor:cell-menu", ask, { once: true });
    mouse(rows(view)[row]![col]!, "mousedown", { button: 2 });
    expect(mouse(box(view), "contextmenu").defaultPrevented).toBe(true);
    window.removeEventListener("editor:cell-menu", ask);
    expect(request!.returnTo).toBe(box(view));
    return request!.items;
  };
  const labels = (items: MenuItem[]) => items.map((item) => item.label);
  const choose = (items: MenuItem[], label: string) => items.find((item) => item.label === label)!.run();

  it("offers a cell's actions, without those that would end the table", () => {
    const view = show();
    expect(labels(menuOf(view, 1, 1))).toEqual([
      "Insert row above", "Insert row below", "Insert column left", "Insert column right", "Edit as Markdown", "Delete row", "Delete column",
    ]);
    expect(labels(menuOf(view, 0, 1))).toEqual([
      "Insert row below", "Insert column left", "Insert column right", "Edit as Markdown", "Delete column",
    ]);
    expect(labels(menuOf(show("| a |\n| - |"), 0, 0))).not.toContain("Delete column");
  });

  it("changes the table and goes on in the right cell, each as one step to undo", () => {
    const view = show();
    choose(menuOf(view, 1, 1), "Insert row above");
    expect(at(view)).toEqual([1, 0]);
    choose(menuOf(view, 2, 1), "Insert column left");
    expect(at(view)).toEqual([2, 1]);
    choose(menuOf(view, 2, 2), "Delete row");
    expect(at(view)).toEqual([2, 2]);
    choose(menuOf(view, 0, 0), "Delete column");
    expect(at(view)).toEqual([0, 0]);
    expect(text(view)).toContain("|  | Status |\n| --- | -----: |\n|  |  |\n|  |\n");
    for (let step = 0; step < 4; step++) undo(view);
    expect(text(view)).toBe(DOC);
  });

  it("opens the Markdown when asked", () => {
    const view = show();
    choose(menuOf(view, 1, 1), "Edit as Markdown");
    view.dispatch({ effects: focusEffect(true) });
    expect(view.hasFocus).toBe(true);
    expect(view.state.selection.main.head).toBe(DOC.indexOf("open"));
    expect(wrap(view)).toBeNull();
  });

  it("keeps the system's menu for text selected in the box", () => {
    const view = show();
    click(view, 1, 1);
    box(view).setSelectionRange(0, 4);
    mouse(box(view), "mousedown", { button: 2 });
    expect(mouse(box(view), "contextmenu").defaultPrevented).toBe(false);
  });

  it("opens the menu from the keyboard", () => {
    const view = show();
    const asked = vi.fn();
    view.dom.addEventListener("editor:cell-menu", asked);
    click(view, 1, 1);
    key(box(view), "F10", { shiftKey: true });
    key(box(view), "ContextMenu");
    expect(asked).toHaveBeenCalledTimes(2);
  });

  it("has a named button for a new row and a new column", () => {
    const view = show();
    const button = (name: string) => wrap(view).querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`)!;
    button("Add a row").click();
    expect(at(view)).toEqual([3, 0]);
    button("Add a column").click();
    expect(at(view)).toEqual([0, 2]);
    expect(text(view)).toBe(
      "Before\n\n| Item | Status |  |\n| :--- | -----: | --- |\n| [[Alpha]] | open |  |\n| Beta |\n|  |  |  |\n\nAfter\n",
    );
  });

  it("keeps the cell while its menu is open, and lets it go when a click elsewhere closes the menu", async () => {
    const view = show();
    click(view, 1, 1);
    const menu = document.createElement("div");
    menu.setAttribute("role", "menu");
    menu.innerHTML = "<button>x</button>";
    document.body.append(menu);
    menu.querySelector("button")!.focus();
    await Promise.resolve();
    expect(at(view)).toEqual([1, 1]);
    menu.remove();
    mouse(document.body);
    expect(box(view)).toBeNull();
  });
});
