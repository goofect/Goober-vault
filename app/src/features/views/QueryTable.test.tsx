// @vitest-environment jsdom
import { render } from "solid-js/web";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueryRow, SavedViewSpec } from "../../host";
import { QueryTable } from "./QueryTable";

const view: Pick<SavedViewSpec, "name" | "fields"> = { name: "Declared view", fields: ["status"] };
const row = (index: number): QueryRow => ({
  entity_id: `entry-${index}`,
  note: `entry-${index}.md`,
  modified: null,
  block_id: null,
  kind: null,
  properties: [{
    key: "status",
    value_type: "text",
    value: index % 2 === 0 ? "Alpha" : "Bravo",
    source: null,
    source_block_id: null,
    origin: "frontmatter",
    axis: null,
    inheritance_depth: 0,
    conflicted: false,
    diagnostics: [],
  }],
  formulas: {},
});

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const clientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");
const originalRowHeight = document.documentElement.style.getPropertyValue("--row-height");

beforeEach(() => {
  const rect = {
    x: 0, y: 0, top: 0, left: 0, right: 720, bottom: 240, width: 720, height: 240,
    toJSON() {},
  };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  document.documentElement.style.setProperty("--row-height", "28px");
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 720 });
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
  if (clientWidth) Object.defineProperty(HTMLElement.prototype, "clientWidth", clientWidth);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
  if (originalRowHeight) document.documentElement.style.setProperty("--row-height", originalRowHeight);
  else document.documentElement.style.removeProperty("--row-height");
});

describe("QueryTable", () => {
  it("draws rows that arrive later, also after it had gone empty, and follows scrolling", async () => {
    const [rows, setRows] = createSignal<QueryRow[]>([]);
    dispose = render(() => <QueryTable view={view} rows={rows()} />, root);
    const tick = () => new Promise((resolve) => setTimeout(resolve, 20));
    const drawn = () => [...root.querySelectorAll<HTMLElement>(".query-table-row")].map((element) => element.textContent!);
    await tick();
    const many = Array.from({ length: 200 }, (_, index) => row(index));
    setRows(many);
    await tick();
    expect(drawn().join()).toContain("entry-0");

    setRows([]);
    await tick();
    setRows(many);
    await tick();
    const scroller = root.querySelector<HTMLElement>(".query-table-scroll")!;
    Object.defineProperty(scroller, "scrollTop", { configurable: true, get: () => 100 * 28 });
    scroller.dispatchEvent(new Event("scroll"));
    await tick();
    expect(drawn().join()).toContain("entry-100");
  });

  it("keeps the DOM bounded for a large result and retains grid semantics", async () => {
    const rows = Array.from({ length: 10_000 }, (_, index) => row(index));
    dispose = render(() => <QueryTable view={view} rows={rows} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const grid = root.querySelector<HTMLElement>("[role='grid']")!;
    const renderedRows = root.querySelectorAll("[role='row']");
    const canvas = root.querySelector<HTMLElement>(".query-table-canvas")!;
    console.info("W1_VIRTUAL_ROWS=" + JSON.stringify({ surface: "query_table", total: rows.length, rendered: renderedRows.length, includes_header: true }));
    expect(renderedRows.length).toBeGreaterThan(8);
    expect(renderedRows.length).toBeLessThan(100);
    expect(parseFloat(canvas.style.height)).toBeGreaterThan(10_000 * 20);
    expect(grid.getAttribute("aria-rowcount")).toBe("10001");
    expect(grid.getAttribute("aria-colcount")).toBe("2");
    expect(root.querySelector(".query-table-header-cell.query-table-pinned")?.textContent).toBe("Name");
  });

  it("applies typed row styles as fixed custom properties", async () => {
    const styled = {
      ...row(0),
      rules: { styles: [{ target: "row" as const, set: { accent: "var(--accent)", style_tag: ["dense-row"] } }], diagnostics: [] },
    };
    dispose = render(() => <QueryTable view={view} rows={[styled]} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const rendered = root.querySelector<HTMLElement>(".query-table-row")!;
    expect(rendered.style.getPropertyValue("--rule-accent")).toBe("var(--accent)");
    expect(rendered.getAttribute("data-style")).toBe("dense-row");
  });

  it("keeps a far active cell announced without unbounding the rendered rows", async () => {
    const rows = Array.from({ length: 10_000 }, (_, index) => row(index));
    dispose = render(() => <QueryTable view={view} rows={rows} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const grid = root.querySelector<HTMLElement>("[role='grid']")!;
    grid.focus();
    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "End", ctrlKey: true, bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    const activeId = grid.getAttribute("aria-activedescendant");
    const active = activeId ? document.getElementById(activeId) : null;
    expect(active).not.toBeNull();
    expect(active?.getAttribute("aria-colindex")).toBe("2");
    expect(active?.closest("[role='row']")?.getAttribute("aria-rowindex")).toBe("10001");
    expect(root.querySelectorAll("[role='row']").length).toBeLessThan(100);
  });

  it("keeps logical row focus through sorting and edits only on Enter", async () => {
    const edit = vi.fn();
    const open = vi.fn();
    const first = row(0);
    const second = row(1);
    const [rows, setRows] = createSignal([first, second]);
    dispose = render(() => <QueryTable view={view} rows={rows()} onEditCell={edit} onOpenEntry={open} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const grid = root.querySelector<HTMLElement>("[role='grid']")!;
    grid.focus();
    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    let activeId = grid.getAttribute("aria-activedescendant");
    expect(document.getElementById(activeId!)?.closest("[role='row']")?.getAttribute("aria-rowindex")).toBe("3");
    expect(edit).not.toHaveBeenCalled();

    setRows([second, first]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(document.getElementById(activeId!)?.closest("[role='row']")?.getAttribute("aria-rowindex")).toBe("2");
    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    activeId = grid.getAttribute("aria-activedescendant");
    expect(edit).toHaveBeenCalledWith(second, "status");
    expect(open).not.toHaveBeenCalled();
    expect(document.getElementById(activeId!)).not.toBeNull();
  });

  it("keeps the active cell name and ARIA position with its row through reorder and recycling", async () => {
    const rows = Array.from({ length: 10_000 }, (_, index) => row(index));
    const [result, setResult] = createSignal(rows);
    dispose = render(() => <QueryTable view={view} rows={result()} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const grid = root.querySelector<HTMLElement>("[role='grid']")!;
    grid.focus();
    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    const activeId = grid.getAttribute("aria-activedescendant")!;
    const activeName = "entry-0.md, status: Alpha";
    const activeCell = document.getElementById(activeId);
    expect(activeCell?.getAttribute("role")).toBe("gridcell");
    expect(activeCell?.getAttribute("aria-label")).toBe(activeName);
    expect(activeCell?.getAttribute("aria-colindex")).toBe("2");
    expect(activeCell?.closest("[role='row']")?.getAttribute("role")).toBe("row");
    expect(activeCell?.closest("[role='row']")?.getAttribute("aria-rowindex")).toBe("2");

    setResult([rows[1], rows[0], ...rows.slice(2)]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(grid.getAttribute("aria-activedescendant")).toBe(activeId);
    expect(document.getElementById(activeId)?.getAttribute("aria-label")).toBe(activeName);
    expect(document.getElementById(activeId)?.closest("[role='row']")?.getAttribute("aria-rowindex")).toBe("3");

    grid.scrollTop = 50_000;
    grid.dispatchEvent(new Event("scroll"));
    await new Promise((resolve) => setTimeout(resolve, 50));
    const recycled = document.getElementById(activeId);
    expect(grid.scrollTop).toBeGreaterThan(0);
    expect(recycled?.getAttribute("aria-label")).toBe(activeName);
    expect(recycled?.closest("[role='row']")?.getAttribute("aria-rowindex")).toBe("3");
    expect(root.querySelectorAll("[role='row']").length).toBeLessThan(100);
  });

  it("stays where it was scrolled when the rows are read again, and follows the arrow keys", async () => {
    const [rows, setRows] = createSignal(Array.from({ length: 100 }, (_, index) => row(index)));
    dispose = render(() => <QueryTable view={view} rows={rows()} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    const grid = root.querySelector<HTMLElement>(".query-table-scroll")!;
    Object.defineProperty(grid, "scrollTop", { configurable: true, writable: true, value: 1400 });
    const scrollTo = vi.fn();
    grid.scrollTo = scrollTo;
    grid.dispatchEvent(new Event("scroll"));

    // An index pass, then another page: the selection is still the first row.
    setRows(rows().map((entry) => ({ ...entry })));
    setRows([...rows(), row(100)]);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(scrollTo).not.toHaveBeenCalled();

    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(scrollTo).toHaveBeenCalled();
  });

  it("shrinks a scrolled table again and again, and each row still shows one entry", async () => {
    document.documentElement.style.setProperty("--row-height", "64px");
    let left = Array.from({ length: 100 }, (_, index) => row(index));
    const [rows, setRows] = createSignal(left);
    const open = vi.fn();
    dispose = render(() => <QueryTable view={view} rows={rows()} onOpenEntry={open} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    const grid = root.querySelector<HTMLElement>(".query-table-scroll")!;
    Object.defineProperty(grid, "scrollTop", { configurable: true, writable: true, value: 0 });
    for (const top of [1540, 3080, 6160, 2053, 0, 3080, 6160]) {
      grid.scrollTop = top;
      grid.dispatchEvent(new Event("scroll"));
      await new Promise((resolve) => setTimeout(resolve, 0));
    }

    for (const gone of [90, 95, 85, 97]) {
      left = left.filter((entry) => entry.entity_id !== `entry-${gone}`);
      setRows(left);
      await new Promise((resolve) => setTimeout(resolve, 0));
      const names = [...root.querySelectorAll<HTMLElement>(".query-table-row .query-table-pinned")];
      expect(names.map((cell) => cell.textContent)).not.toContain(`entry-${gone}`);
      expect(names.map((cell) => cell.textContent)).toContain("entry-99");
      for (const cell of names) {
        cell.click();
        expect(open.mock.lastCall![0].note).toBe(`${cell.textContent}.md`);
      }
    }
  });

  it("sizes virtual rows from the semantic row-height token", async () => {
    document.documentElement.style.setProperty("--row-height", "40px");
    const rows = Array.from({ length: 1_000 }, (_, index) => row(index));
    dispose = render(() => <QueryTable view={view} rows={rows} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const canvas = root.querySelector<HTMLElement>(".query-table-canvas")!;
    expect(parseFloat(canvas.style.height)).toBe(40_000);
  });

  it("uses a finite fallback when the row-height token is unavailable", async () => {
    document.documentElement.style.removeProperty("--row-height");
    const rows = Array.from({ length: 1_000 }, (_, index) => row(index));
    dispose = render(() => <QueryTable view={view} rows={rows} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const canvas = root.querySelector<HTMLElement>(".query-table-canvas")!;
    expect(parseFloat(canvas.style.height)).toBe(28_000);
  });

  it("keeps a heading and a value in their own box, so a long one is cut with an ellipsis", async () => {
    dispose = render(() => <QueryTable view={view} rows={[row(0)]} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const texts = [...root.querySelectorAll(".query-table-header-cell > .query-table-text, .query-table-cell > .query-table-text")];
    expect(texts.map((element) => element.textContent)).toEqual(["Name", "status", "entry-0", "Alpha"]);
  });

  it("opens an entry whose name is clicked, and only selects other cells", async () => {
    const open = vi.fn();
    const edit = vi.fn();
    dispose = render(() => <QueryTable view={view} rows={[row(0)]} onEditCell={edit} onOpenEntry={open} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const cells = root.querySelectorAll<HTMLElement>("[role='gridcell']");

    cells[1].click();
    expect(open).not.toHaveBeenCalled();
    expect(edit).not.toHaveBeenCalled();

    cells[0].click();
    expect(open).toHaveBeenCalledOnce();
    expect(open).toHaveBeenCalledWith(row(0), expect.anything());
  });

  it("opens the focused entry only on Enter and keeps an empty view explicit", async () => {
    const open = vi.fn();
    dispose = render(() => <QueryTable view={view} rows={[row(0)]} onOpenEntry={open} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const grid = root.querySelector<HTMLElement>("[role='grid']")!;
    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(open).toHaveBeenCalledWith(row(0), expect.anything());

    dispose();
    dispose = render(() => <QueryTable view={view} rows={[]} />, root);
    expect(root.querySelector("[role='status']")?.textContent).toBe("No entries.");
  });

  it("scrolls sideways to the selected column, clear of the pinned one", async () => {
    dispose = render(() => <QueryTable view={{ name: "Wide", fields: ["status", "owner", "due"] }} rows={[row(0)]} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const grid = root.querySelector<HTMLElement>("[role='grid']")!;
    // Four columns of 300 in a grid 720 wide.
    root.querySelectorAll<HTMLElement>("[role='columnheader']").forEach((header, index) => {
      Object.defineProperty(header, "offsetLeft", { value: index * 300 });
      Object.defineProperty(header, "offsetWidth", { value: 300 });
    });
    let scrolled = 0;
    Object.defineProperty(grid, "scrollLeft", { get: () => scrolled, set: (value: number) => { scrolled = value; } });
    const press = (key: string) => grid.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));

    press("End");
    expect(scrolled).toBe(480);
    press("ArrowLeft");
    expect(scrolled).toBe(300);
    press("ArrowLeft");
    expect(scrolled).toBe(0);
  });
});
