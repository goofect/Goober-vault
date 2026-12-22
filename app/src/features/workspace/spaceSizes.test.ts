import { createDockview, Orientation, type DockviewApi, type SerializedDockview } from "dockview";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import type { Keep } from "./fitSizes";
import { foldable, SpaceSizes } from "./spaceSizes";

const leaf = (id: string, size: number) => ({ type: "leaf", size, data: { id, views: [`${id}-panel`], activeView: `${id}-panel` } });
const layout = (): SerializedDockview => ({
  grid: {
    width: 1000, height: 600, orientation: Orientation.HORIZONTAL,
    root: { type: "branch", size: 600, data: [
      leaf("a", 200), leaf("b", 500),
      { type: "branch", size: 300, data: [leaf("c", 400), leaf("d", 200)] },
    ] },
  },
  panels: Object.fromEntries(["a", "b", "c", "d"].map((id) => [`${id}-panel`, { id: `${id}-panel`, contentComponent: "item", title: id }])),
} as unknown as SerializedDockview);

let host: HTMLDivElement;
let api: DockviewApi;
let folds: SpaceSizes;
let keeps: Record<string, Keep>;
const elementOf = (id: string) => (api.getGroup(id) as unknown as { element: HTMLElement }).element;
const widths = () => ["a", "b", "c"].map((id) => api.getGroup(id)!.api.width);

beforeAll(() => {
  globalThis.ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} } as never;
});

function open() {
  host = document.createElement("div");
  document.body.append(host);
  api = createDockview(host, { proportionalLayout: true, createComponent: () => ({ element: document.createElement("p"), init() {} }) });
  api.layout(1000, 600);
  api.fromJSON(layout());
  keeps = {};
  folds = new SpaceSizes(api, {
    strip: () => ({ width: 36, height: 40 }),
    keeps: () => keeps,
    onKept: (id, keep) => { keeps = { ...keeps, [id]: keep }; },
  });
}

afterEach(() => { api?.dispose(); host?.remove(); });

describe("foldable", () => {
  it("always leaves one space open in each row and column", () => {
    expect(foldable(layout(), ["a", "b", "c", "d"])).toEqual(["a", "b", "c"]);
    expect(foldable(layout(), ["gone"])).toEqual([]);
  });
});

describe("folding", () => {
  it("folds a space to a strip, gives its room away, and puts it back", () => {
    open();
    folds.apply(["a"]);
    expect(widths()[0]).toBe(36);
    expect(widths().reduce((sum, width) => sum + width)).toBe(1000);
    expect(elementOf("a").classList.contains("workspace-space-folded")).toBe(true);
    folds.apply([]);
    expect(widths()[0]).toBe(200);
    expect(elementOf("a").classList.contains("workspace-space-folded")).toBe(false);
  });

  it("folds a space in a column to the height of its name", () => {
    open();
    folds.apply(["d"]);
    expect(api.getGroup("d")!.api.height).toBe(40);
    expect(api.getGroup("c")!.api.height).toBe(560);
  });

  it("keeps a strip a strip when the window changes size", () => {
    open();
    folds.apply(["a"]);
    folds.layout(700, 600);
    expect(widths()[0]).toBe(36);
    folds.apply([]);
    expect(widths()[0]).toBe(140);
  });

  it("never reports a strip as a size somebody chose", () => {
    open();
    folds.apply(["a"]);
    folds.apply(["a", "d"]);
    const root = folds.picture().grid.root as unknown as { data: { size: number; data: { size: number }[] }[] };
    const all = root.data.reduce((sum, child) => sum + child.size, 0);
    expect(root.data[0].size / all).toBeCloseTo(0.2, 2);
    const column = root.data[2].data;
    expect(column[1].size / (column[0].size + column[1].size)).toBeCloseTo(1 / 3, 2);
  });

  it("follows a strip that ends up in a row, and opens the last space left", () => {
    open();
    folds.apply(["d"]);
    api.removePanel(api.getPanel("c-panel")!);
    folds.apply(["d"]);
    expect([api.getGroup("d")!.api.width, api.getGroup("d")!.api.height]).toEqual([36, 600]);
    api.removePanel(api.getPanel("a-panel")!);
    api.removePanel(api.getPanel("b-panel")!);
    folds.apply(["d"]);
    expect(folds.folded.size).toBe(0);
    expect(api.getGroup("d")!.api.width).toBe(1000);
  });
});

describe("keeping a size", () => {
  it("holds a width while the others stretch in their own proportion", () => {
    open();
    keeps = { a: { width: 200 } };
    folds.apply([]);
    folds.layout(1400, 600);
    expect(widths()).toEqual([200, 750, 450]);
    folds.layout(1000, 600);
    expect(widths()).toEqual([200, 500, 300]);
  });

  it("holds the width of a column, and a height in it", () => {
    open();
    keeps = { d: { width: 300, height: 200 } };
    folds.apply([]);
    folds.layout(1700, 900);
    expect(widths()).toEqual([400, 1000, 300]);
    expect([api.getGroup("c")!.api.height, api.getGroup("d")!.api.height]).toEqual([700, 200]);
  });

  it("does not take the window for a drag when Dockview resized first", () => {
    open();
    keeps = { a: { width: 200 } };
    folds.apply([]);
    api.layout(1400, 600);
    folds.picture();
    folds.layout(1400, 600);
    expect(keeps.a.width).toBe(200);
    expect(widths()).toEqual([200, 750, 450]);
  });

  it("keeps the size it was dragged to, and saves no share for a change of the window", () => {
    open();
    keeps = { a: { width: 200 } };
    folds.apply([]);
    const shares = () => {
      const { data } = folds.picture().grid.root as unknown as { data: { size: number }[] };
      const all = data.reduce((sum, child) => sum + child.size, 0);
      return data.map((child) => child.size / all);
    };
    const before = shares();
    folds.layout(1600, 600);
    shares().forEach((share, index) => expect(share).toBeCloseTo(before[index], 3));

    api.getGroup("a")!.api.setSize({ width: 260 });
    folds.picture();
    expect(keeps.a.width).toBe(260);
    folds.layout(1000, 600);
    expect(widths()[0]).toBe(260);
  });

  it("folds a space that keeps its size, and gives the size back", () => {
    open();
    keeps = { a: { width: 200 } };
    folds.apply(["a"]);
    folds.layout(1400, 600);
    expect(widths()[0]).toBe(36);
    folds.apply([]);
    expect(widths()).toEqual([200, 750, 450]);
  });
});
