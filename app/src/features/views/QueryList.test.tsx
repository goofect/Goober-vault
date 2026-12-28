// @vitest-environment jsdom
import { render } from "solid-js/web";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueryRow, SavedViewSpec } from "../../host";
import { notifyAppearanceChanged } from "../../state/appearance";
import { QueryList } from "./QueryList";

const view: Pick<SavedViewSpec, "name" | "fields"> = { name: "Declared list", fields: ["status"] };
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
const originalListRowHeight = document.documentElement.style.getPropertyValue("--list-row-height");

beforeEach(() => {
  const rect = {
    x: 0, y: 0, top: 0, left: 0, right: 720, bottom: 240, width: 720, height: 240,
    toJSON() {},
  };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 720 });
  document.documentElement.style.setProperty("--list-row-height", "64px");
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
  if (originalListRowHeight) document.documentElement.style.setProperty("--list-row-height", originalListRowHeight);
  else document.documentElement.style.removeProperty("--list-row-height");
});

describe("QueryList", () => {
  it("draws rows that arrive later, also after it had gone empty, and follows scrolling", async () => {
    const [rows, setRows] = createSignal<QueryRow[]>([]);
    dispose = render(() => <QueryList view={view} rows={rows()} />, root);
    const tick = () => new Promise((resolve) => setTimeout(resolve, 20));
    const drawn = () => [...root.querySelectorAll<HTMLElement>(".query-list-option")].map((element) => element.textContent!);
    await tick();
    const many = Array.from({ length: 200 }, (_, index) => row(index));
    setRows(many);
    await tick();
    expect(drawn().join()).toContain("entry-0");

    setRows([]);
    await tick();
    setRows(many);
    await tick();
    const scroller = root.querySelector<HTMLElement>(".query-list-scroll")!;
    Object.defineProperty(scroller, "scrollTop", { configurable: true, get: () => 100 * 64 });
    scroller.dispatchEvent(new Event("scroll"));
    await tick();
    expect(drawn().join()).toContain("entry-100");
  });

  it("keeps the DOM bounded and exposes listbox position and item text", async () => {
    const rows = Array.from({ length: 10_000 }, (_, index) => row(index));
    dispose = render(() => <QueryList view={view} rows={rows} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const list = root.querySelector<HTMLElement>("[role='listbox']")!;
    const options = root.querySelectorAll("[role='option']");
    const canvas = root.querySelector<HTMLElement>(".query-list-canvas")!;
    console.info("W1_VIRTUAL_ROWS=" + JSON.stringify({ surface: "query_list", total: rows.length, rendered: options.length }));
    expect(options.length).toBeGreaterThan(8);
    expect(options.length).toBeLessThan(100);
    expect(parseFloat(canvas.style.height)).toBeGreaterThan(10_000 * 50);
    expect(list.getAttribute("aria-label")).toBe("Declared list");
    expect(root.querySelector("[role='option']")?.getAttribute("aria-setsize")).toBe("10000");
    expect(root.querySelector("[role='option']")?.getAttribute("aria-label")).toContain("status: Alpha");
  });

  it("sizes virtual rows from the semantic list-height token", async () => {
    document.documentElement.style.setProperty("--list-row-height", "72px");
    dispose = render(() => <QueryList view={view} rows={[row(0), row(1), row(2)]} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    expect(parseFloat(root.querySelector<HTMLElement>(".query-list-canvas")!.style.height)).toBe(216);
  });

  it("remeasures virtual rows when appearance changes their semantic height", async () => {
    const rows = [row(0), row(1), row(2)];
    dispose = render(() => <QueryList view={view} rows={rows} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    const canvas = root.querySelector<HTMLElement>(".query-list-canvas")!;
    expect(parseFloat(canvas.style.height)).toBe(192);

    document.documentElement.style.setProperty("--list-row-height", "72px");
    notifyAppearanceChanged();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(parseFloat(canvas.style.height)).toBe(216);
  });

  it("applies typed row styles as fixed custom properties", async () => {
    const styled = {
      ...row(0),
      rules: { styles: [{ target: "row" as const, set: { surface: "rgb(1, 2, 3)", opacity: 0.5, style_tag: ["compact"] } }], diagnostics: [] },
    };
    dispose = render(() => <QueryList view={view} rows={[styled]} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const option = root.querySelector<HTMLElement>("[role='option']")!;
    expect(option.style.getPropertyValue("--rule-surface")).toBe("rgb(1, 2, 3)");
    expect(option.style.getPropertyValue("--rule-opacity")).toBe("0.5");
    expect(option.getAttribute("data-style")).toBe("compact");
  });

  it("keeps focus on the same entry after reorder and opens only on Enter", async () => {
    const open = vi.fn();
    const first = row(0);
    const second = row(1);
    const [rows, setRows] = createSignal([first, second]);
    dispose = render(() => <QueryList view={view} rows={rows()} onOpenEntry={open} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const list = root.querySelector<HTMLElement>("[role='listbox']")!;
    list.focus();
    list.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    const activeId = list.getAttribute("aria-activedescendant");
    expect(document.getElementById(activeId!)?.getAttribute("aria-label")).toContain("entry-1.md");
    expect(open).not.toHaveBeenCalled();

    setRows([second, first]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(document.getElementById(activeId!)?.getAttribute("aria-posinset")).toBe("1");

    list.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(open).toHaveBeenCalledOnce();
    expect(open).toHaveBeenCalledWith(second, expect.anything());
  });

  it("opens an entry that is clicked", async () => {
    const open = vi.fn();
    dispose = render(() => <QueryList view={view} rows={[row(0), row(1)]} onOpenEntry={open} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    root.querySelectorAll<HTMLElement>("[role='option']")[1].click();
    expect(open).toHaveBeenCalledOnce();
    expect(open).toHaveBeenCalledWith(row(1), expect.anything());
  });

  it("announces an empty result without creating an empty option", () => {
    dispose = render(() => <QueryList view={view} rows={[]} />, root);
    expect(root.querySelector("[role='status']")?.textContent).toBe("No entries.");
    expect(root.querySelector("[role='option']")).toBeNull();
  });
  it("stays where it was scrolled when the rows are read again, and follows the arrow keys", async () => {
    const [rows, setRows] = createSignal(Array.from({ length: 100 }, (_, index) => row(index)));
    dispose = render(() => <QueryList view={view} rows={rows()} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    const scroller = root.querySelector<HTMLElement>(".query-list-scroll")!;
    Object.defineProperty(scroller, "scrollTop", { configurable: true, writable: true, value: 3200 });
    const scrollTo = vi.fn();
    scroller.scrollTo = scrollTo;
    scroller.dispatchEvent(new Event("scroll"));

    setRows(rows().map((entry) => ({ ...entry })));
    setRows([...rows(), row(100)]);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(scrollTo).not.toHaveBeenCalled();

    scroller.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(scrollTo).toHaveBeenCalled();
  });

  it("shrinks a scrolled list again and again, and each row still opens the entry it shows", async () => {
    let left = Array.from({ length: 100 }, (_, index) => row(index));
    const [rows, setRows] = createSignal(left);
    const open = vi.fn();
    dispose = render(() => <QueryList view={view} rows={rows()} onOpenEntry={open} />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    const scroller = root.querySelector<HTMLElement>(".query-list-scroll")!;
    Object.defineProperty(scroller, "scrollTop", { configurable: true, writable: true, value: 0 });
    // Down, back and down again: rows come and go, as they do under a real wheel.
    for (const top of [1540, 3080, 6160, 2053, 0, 3080, 6160]) {
      scroller.scrollTop = top;
      scroller.dispatchEvent(new Event("scroll"));
      await new Promise((resolve) => setTimeout(resolve, 0));
    }

    for (const gone of [90, 95, 85, 97]) {
      left = left.filter((entry) => entry.entity_id !== `entry-${gone}`);
      setRows(left);
      await new Promise((resolve) => setTimeout(resolve, 0));
      const shown = [...root.querySelectorAll<HTMLElement>(".query-list-option")];
      const names = shown.map((element) => element.querySelector(".query-list-entry")!.textContent!);
      expect(names).not.toContain(`entry-${gone}`);
      expect(names).toContain("entry-99");
      for (const [index, element] of shown.entries()) {
        element.click();
        expect(open.mock.lastCall![0].note).toBe(`${names[index]}.md`);
      }
    }
  });

});

describe("QueryList rows", () => {
  it("places each row below the height of the one above, so fields can wrap", async () => {
    const offsetHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight")!;
    Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 100 });
    const root = document.createElement("div");
    document.body.append(root);
    document.documentElement.style.setProperty("--list-row-height", "64px");
    const rect = HTMLElement.prototype.getBoundingClientRect;
    HTMLElement.prototype.getBoundingClientRect = () => ({ width: 720, height: 240 }) as DOMRect;
    const dispose = render(() => <QueryList view={view} rows={[row(0), row(1)]} />, root);
    try {
      await vi.waitFor(() => expect([...root.querySelectorAll<HTMLElement>("[role='option']")].map((option) => option.style.transform))
        .toEqual(["translateY(0px)", "translateY(100px)"]));
      expect(root.querySelector<HTMLElement>(".query-list-canvas")!.style.height).toBe("200px");
    } finally {
      dispose();
      root.remove();
      HTMLElement.prototype.getBoundingClientRect = rect;
      Object.defineProperty(HTMLElement.prototype, "offsetHeight", offsetHeight);
    }
  });

  it("names the folder of an entry in one, and nothing for one at the top", async () => {
    const root = document.createElement("div");
    document.body.append(root);
    const view = { id: "v", name: "v", kind: "list", fields: [] } as never;
    const rows = ["Alpha.md", "Group/Nested/Entry.md"].map((note) => ({
      entity_id: note, note, modified: null, block_id: null, kind: null, properties: [], formulas: {},
    }));
    document.documentElement.style.setProperty("--list-row-height", "64px");
    const dispose = render(() => <QueryList view={view} rows={rows} />, root);
    await vi.waitFor(() => expect(root.querySelectorAll("[role='option']")).toHaveLength(2));
    expect([...root.querySelectorAll(".query-list-path")].map((path) => path.textContent)).toEqual(["Group/Nested"]);
    dispose();
    root.remove();
  });
});
