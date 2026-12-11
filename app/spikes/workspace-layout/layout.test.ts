// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import type { SerializedDockview } from "dockview";
import type { LayoutDocument, LayoutNode, LayoutPanelEntry } from "../../src/host";
import { projectLayoutToDockview } from "../../src/features/workspace/layoutProjection";

function rootSizes(api: { toJSON(): SerializedDockview }): number[] {
  const data = api.toJSON().grid.root.data;
  if (!Array.isArray(data)) throw new Error("Expected a split root with child sizes.");
  return data.map((node) => {
    if (typeof node.size !== "number") throw new Error("Expected Dockview to serialize each child size.");
    return node.size;
  });
}

function setContainerSize(element: HTMLElement, width: number, height: number) {
  let currentWidth = width;
  let currentHeight = height;
  Object.defineProperties(element, {
    clientWidth: { configurable: true, get: () => currentWidth },
    clientHeight: { configurable: true, get: () => currentHeight },
    getBoundingClientRect: {
      configurable: true,
      value: () => ({
        x: 0,
        y: 0,
        top: 0,
        left: 0,
        right: currentWidth,
        bottom: currentHeight,
        width: currentWidth,
        height: currentHeight,
        toJSON() {},
      }),
    },
  });
  return (nextWidth: number, nextHeight: number) => {
    currentWidth = nextWidth;
    currentHeight = nextHeight;
  };
}

function panel(id: string): LayoutPanelEntry {
  return {
    entry_type: "panel",
    id,
    name: id,
    kind: "note",
    source: "focus",
    scope: "follows_focus",
    raw: { id, name: id, kind: "note", source: "focus", scope: "follows_focus" },
  };
}

function manyPanelLayout(): LayoutDocument {
  let panelIndex = 0;
  const columns: LayoutNode[] = Array.from({ length: 5 }, (_, columnIndex) => ({
    node_type: "split",
    id: `group-column-${columnIndex}`,
    direction: "column",
    children: Array.from({ length: 8 }, (_, groupIndex) => {
      const groupId = columnIndex * 8 + groupIndex;
      const panels = [panel(`item-${panelIndex++}`), panel(`entry-${panelIndex++}`)];
      return {
        weight: 1,
        node: { node_type: "tabs", id: `group-${groupId}`, panels },
      };
    }),
  }));
  const root: LayoutNode = {
    node_type: "split",
    id: "group-root",
    direction: "row",
    children: columns.map((node) => ({ weight: 1, node })),
  };
  return {
    spec: { format: 1, id: "layout-restore-measurement", name: null, root },
    hash: "measurement",
    read_only: false,
    diagnostics: [],
    raw: {},
  };
}

describe("workspace layout sizing spike", () => {
  it("keeps group proportions on resize and JSON restore", async () => {
    const oldResizeObserver = globalThis.ResizeObserver;
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;

    const { createDockview } = await import("dockview");
    const make = (root: HTMLElement) => createDockview(root, {
      proportionalLayout: true,
      createComponent: () => ({ element: document.createElement("div"), init() {}, update() {}, dispose() {} }),
    });

    const originalRoot = document.createElement("div");
    document.body.append(originalRoot);
    const resizeOriginal = setContainerSize(originalRoot, 1000, 600);
    const original = make(originalRoot);
    const restoredRoot = document.createElement("div");
    document.body.append(restoredRoot);
    setContainerSize(restoredRoot, 1200, 800);
    const restored = make(restoredRoot);

    try {
      original.addPanel({ id: "item", component: "fixture", title: "item" });
      original.addPanel({
        id: "entry",
        component: "fixture",
        title: "entry",
        position: { referencePanel: "item", direction: "right" },
      });
      original.layout(1000, 600);
      original.getPanel("entry")!.group.api.setSize({ width: 350 });

      const saved = original.toJSON();
      expect(saved.grid.width).toBe(1000);
      expect(rootSizes(original)).toEqual([650, 350]);

      resizeOriginal(1400, 600);
      original.layout(1400, 600);
      expect(rootSizes(original)).toEqual([910, 490]);

      restored.fromJSON(saved, { reuseExistingPanels: false });
      restored.layout(1200, 800);
      expect(rootSizes(restored)).toEqual([780, 420]);
    } finally {
      original.dispose();
      restored.dispose();
      originalRoot.remove();
      restoredRoot.remove();
      if (oldResizeObserver === undefined) delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
      else globalThis.ResizeObserver = oldResizeObserver;
    }
  });

  it("measures projection and Dockview restore for a layout with many panels", async () => {
    const oldResizeObserver = globalThis.ResizeObserver;
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;

    const { createDockview } = await import("dockview");
    const layout = manyPanelLayout();
    const samples: number[] = [];
    try {
      for (let index = 0; index < 95; index++) {
        const root = documentElement();
        const started = performance.now();
        const projection = projectLayoutToDockview(layout, 1200, 800);
        expect(projection.ok).toBe(true);
        if (!projection.ok) {
          root.remove();
          return;
        }
        const api = createDockview(root, {
          proportionalLayout: true,
          createComponent: () => ({ element: globalThis.document.createElement("div"), init() {}, update() {}, dispose() {} }),
        });
        try {
          api.fromJSON(projection.layout, { reuseExistingPanels: false });
          api.layout(1200, 800);
          const restored = api.toJSON();
          expect(Object.keys(restored.panels)).toHaveLength(80);
          expect(restored.grid.root).toBeDefined();
          if (index >= 5) samples.push(performance.now() - started);
        } finally {
          api.dispose();
          root.remove();
        }
      }
    } finally {
      if (oldResizeObserver === undefined) delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
      else globalThis.ResizeObserver = oldResizeObserver;
    }

    const sorted = [...samples].sort((left, right) => left - right);
    const median = (sorted[44]! + sorted[45]!) / 2;
    const p95 = sorted[Math.ceil(sorted.length * 0.95) - 1]!;
    console.info("WORKSPACE_LAYOUT_RESTORE_MS=" + JSON.stringify({
      environment: navigator.userAgent,
      panels: 80,
      groups: 40,
      warmups: 5,
      samples: sorted.length,
      includes: "layout projection, Dockview creation, fromJSON, and first layout",
      median_ms: Math.round(median * 100) / 100,
      p95_ms: Math.round(p95 * 100) / 100,
      max_ms: Math.round(sorted.at(-1)! * 100) / 100,
    }));
  }, 30_000);
});

function documentElement(): HTMLElement {
  const root = globalThis.document.createElement("div");
  globalThis.document.body.append(root);
  setContainerSize(root, 1200, 800);
  return root;
}
