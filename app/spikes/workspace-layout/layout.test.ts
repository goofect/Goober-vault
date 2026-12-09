// @vitest-environment jsdom
import { describe, expect, it } from "vitest";

type SizeNode = { size: number };

function rootSizes(api: { toJSON(): { grid: { root: { data: SizeNode[] } } } }): number[] {
  return api.toJSON().grid.root.data.map((node) => node.size);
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
});
