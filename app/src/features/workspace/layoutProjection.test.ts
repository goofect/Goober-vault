// @vitest-environment jsdom
import { createDockview, Orientation, type SerializedDockview, type SerializedGridObject } from "dockview";
import { describe, expect, it, vi } from "vitest";
import type { LayoutDocument, LayoutNode, LayoutPanelEntry } from "../../host";
import { panelStateHash, panelStateHashes, projectLayoutAreas, projectLayoutToDockview } from "./layoutProjection";
import { fallbackLayoutDocument, fallbackLayoutRaw } from "./fallbackLayout";
import { captureLayoutPanelMoves } from "./layoutMovement";
import { captureLayoutWeights } from "./layoutWeights";
import { installSplitKeyboardResize } from "./splitKeyboardResize";

function panel(id: string, kind: "editor" | "record" | "list" | "table" | "diagnostics" = "editor"): LayoutPanelEntry {
  const raw = { id, name: id, kind };
  if (kind === "editor") return { kind, id, name: id, follow_focus: true, raw };
  if (kind === "record") return { kind, id, name: id, follow_focus: true, raw };
  if (kind === "diagnostics") return { kind, id, name: id, raw };
  return { kind, id, name: id, source: { folder: "/" }, follow_focus: false, raw: { ...raw, source: { folder: "/" } } };
}

function layoutDocument(root: LayoutNode, diagnostics: LayoutDocument["diagnostics"] = []): LayoutDocument {
  return {
    spec: { format: 2, id: "main", name: null, root, docks: [] },
    hash: "hash",
    read_only: false,
    diagnostics,
    raw: { format: 2, id: "main", root: rawNode(root) },
  };
}

function rawNode(node: LayoutNode): unknown {
  if (node.node_type === "placeholder") return node.raw;
  if (node.node_type === "tabs") {
    return { tabs: node.panels.map((entry) => entry.raw) };
  }
  return {
    type: node.direction,
    weights: node.children.map((child) => child.weight),
    children: node.children.map((child) => rawNode(child.node)),
  };
}

function nestedLayout(): LayoutDocument {
  return layoutDocument({
    node_type: "split",
    id: "root",
    direction: "row",
    children: [
      { weight: 2, node: { node_type: "tabs", id: "left", panels: [panel("item")] } },
      {
        weight: 2,
        node: {
          node_type: "split",
          id: "inner-row",
          direction: "row",
          children: [
            { weight: 1, node: { node_type: "tabs", id: "middle", panels: [panel("entry", "record")] } },
            {
              weight: 3,
              node: {
                node_type: "split",
                id: "right-stack",
                direction: "column",
                children: [
                  { weight: 3, node: { node_type: "tabs", id: "right", panels: [panel("owner", "list")] } },
                  { weight: 1, node: { node_type: "tabs", id: "bottom", panels: [panel("status", "table")] } },
                ],
              },
            },
          ],
        },
      },
    ],
  });
}

type TestGrid =
  | { type: "leaf"; data: { id: string; views: string[]; activeView?: string }; size?: number }
  | { type: "branch"; data: TestGrid[]; size?: number };

function branch(node: SerializedGridObject<unknown>): Extract<TestGrid, { type: "branch" }> {
  expect(node.type).toBe("branch");
  return node as unknown as Extract<TestGrid, { type: "branch" }>;
}

describe("declared layout projection", () => {
  it("tells a note's panel where the properties go, and says nothing of it otherwise", () => {
    const strip = { ...panel("item"), properties: "strip" } as LayoutPanelEntry;
    const projected = projectLayoutToDockview(layoutDocument({ node_type: "tabs", id: "root", panels: [strip, panel("entry")] }), 1000, 600);
    const params = JSON.stringify(projected);
    expect(params.match(/"properties":"strip"/g)?.length).toBe(1);
    expect(params.match(/"properties"/g)?.length).toBe(1);
  });

  it("gives the file tree the buttons its layout names, and none otherwise", () => {
    const files = { kind: "file_tree", id: "files", name: "Files", raw: {} } as LayoutPanelEntry;
    const items = (entry: LayoutPanelEntry) => {
      const projected = projectLayoutToDockview(layoutDocument({ node_type: "tabs", id: "root", panels: [entry] }), 1000, 600);
      if (!projected.ok) throw new Error("The layout was not projected.");
      return projected.layout.panels.files!.params?.items;
    };
    expect(items({ ...files, items: [{ command: "new-note" }] } as LayoutPanelEntry)).toEqual([{ command: "new-note" }]);
    expect(items(files)).toBeUndefined();
  });

  it("hashes kind-specific panel bindings deterministically for device-local settings", () => {
    const first = panelStateHash("table", { folder: "/", tag: "Alpha" }, false, null, null);
    expect(first).toMatch(/^[0-9a-f]{16}$/);
    expect(panelStateHash("table", { tag: "Alpha", folder: "/" }, false, null, null)).toBe(first);
    expect(panelStateHash("list", { folder: "/", tag: "Alpha" }, false, null, null)).not.toBe(first);
    expect(panelStateHash("table", { folder: "/", tag: "Bravo" }, false, null, null)).not.toBe(first);
    expect(panelStateHash("table", { folder: "/", tag: "Alpha" }, true, null, null)).not.toBe(first);

    const document = layoutDocument({ node_type: "tabs", id: "root", panels: [panel("item", "table")] });
    const projected = projectLayoutToDockview(document, 800, 600);
    expect(panelStateHashes(document)).toEqual({
      item: panelStateHash("table", { folder: "/" }, false, null, null),
    });
    expect(projected.ok && projected.layout.panels.item.params).toMatchObject({
      layoutId: "main",
      panelId: "item",
      panelHash: panelStateHash("table", { folder: "/" }, false, null, null),
    });
  });

  it("includes dock panels in device-local panel preference hashes", () => {
    const document = layoutDocument({ node_type: "tabs", id: "root", panels: [panel("main-panel", "list")] });
    document.spec.docks.push({
      id: "dock-left",
      side: "left",
      size: 0.2,
      strip: "folded",
      hidden: false,
      root: { node_type: "tabs", id: "dock-tabs", panels: [panel("dock-panel", "table")] },
    });

    expect(panelStateHashes(document)).toEqual({
      "main-panel": panelStateHash("list", { folder: "/" }, false, null, null),
      "dock-panel": panelStateHash("table", { folder: "/" }, false, null, null),
    });
  });

  it("keeps a hidden dock's panels in the preference hashes so their state survives showing it again", () => {
    const document = layoutDocument({ node_type: "tabs", id: "root", panels: [panel("main-panel", "list")] });
    document.spec.docks.push({
      id: "dock-left",
      side: "left",
      size: 0.2,
      strip: "folded",
      hidden: true,
      root: { node_type: "tabs", id: "dock-tabs", panels: [panel("dock-panel", "table")] },
    });

    expect(Object.keys(panelStateHashes(document)).sort()).toEqual(["dock-panel", "main-panel"]);
  });

  it("keeps the first panel hash when a dock repeats a panel ID", () => {
    const document = layoutDocument({ node_type: "tabs", id: "root", panels: [panel("shared", "list")] });
    document.spec.docks.push({
      id: "dock-left",
      side: "left",
      size: 0.2,
      strip: "folded",
      hidden: false,
      root: { node_type: "tabs", id: "dock-tabs", panels: [panel("shared", "table")] },
    });

    expect(panelStateHashes(document)).toEqual({
      shared: panelStateHash("list", { folder: "/" }, false, null, null),
    });
  });

  it("maps recursive splits, flattens same-axis splits, and applies local active tabs", () => {
    const result = projectLayoutToDockview(nestedLayout(), 1000, 600, { middle: "entry" });
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    expect(result.layout.grid.orientation).toBe(Orientation.HORIZONTAL);
    const root = branch(result.layout.grid.root);
    expect(root.data.map((child) => child.size)).toEqual([500, 125, 375]);
    const right = branch(root.data[2]);
    expect(right.size).toBe(375);
    expect(right.data.map((child) => child.size)).toEqual([450, 150]);

    const middle = root.data[1].data as { id: string; views: string[]; activeView?: string };
    expect(middle).toMatchObject({ id: "middle", views: ["entry"], activeView: "entry" });
    expect(result.layout.panels.entry).toMatchObject({ contentComponent: "record", title: "entry" });
    expect(result.layout.panels.owner).toMatchObject({ contentComponent: "list" });
    expect(result.layout.panels.status).toMatchObject({ contentComponent: "table" });
    expect(result.diagnostics).toEqual([]);
  });

  it("exposes recursive Dockview splitters to pointer and keyboard resizing", async () => {
    const oldResizeObserver = globalThis.ResizeObserver;
    const oldStep = document.documentElement.style.getPropertyValue("--dock-resize-step");
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;

    const projection = projectLayoutToDockview(nestedLayout(), 1000, 600);
    expect(projection.ok).toBe(true);
    if (!projection.ok) return;
    const root = document.createElement("div");
    document.body.append(root);
    const api = createDockview(root, {
      proportionalLayout: true,
      createComponent: () => ({ element: document.createElement("div"), init() {}, dispose() {} }),
    });
    const resizeReported = vi.fn();
    const detachSplitters = installSplitKeyboardResize(root, resizeReported);

    try {
      api.fromJSON(projection.layout, { reuseExistingPanels: false });
      api.layout(1000, 600);
      await new Promise((resolve) => setTimeout(resolve, 0));

      const horizontal = root.querySelector<HTMLElement>(".dv-split-view-container.dv-horizontal > .dv-sash-container > .dv-sash");
      const vertical = root.querySelector<HTMLElement>(".dv-split-view-container.dv-vertical > .dv-sash-container > .dv-sash");
      expect(root.querySelectorAll(".dv-sash")).toHaveLength(3);
      expect(horizontal?.getAttribute("role")).toBe("separator");
      expect(horizontal?.getAttribute("tabindex")).toBe("0");
      expect(horizontal?.getAttribute("aria-orientation")).toBe("vertical");
      expect(vertical?.getAttribute("role")).toBe("separator");
      expect(vertical?.getAttribute("aria-orientation")).toBe("horizontal");

      if (!horizontal || !vertical) throw new Error("Expected horizontal and vertical splitters.");
      const horizontalValueWrites = vi.spyOn(horizontal, "setAttribute");
      const verticalValueWrites = vi.spyOn(vertical, "setAttribute");
      const initialRoot = branch(api.toJSON().grid.root).data.map((child) => child.size ?? 0);
      horizontal.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientX: 0 }));
      document.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 24 }));
      document.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
      const pointerValueWrites = [horizontalValueWrites, verticalValueWrites].map((writes) =>
        writes.mock.calls.filter(([name]) => name === "aria-valuenow").length,
      );
      horizontalValueWrites.mockClear();
      verticalValueWrites.mockClear();
      const pointerRoot = branch(api.toJSON().grid.root).data.map((child) => child.size ?? 0);
      expect(pointerRoot[0]).toBeGreaterThan(initialRoot[0]);
      expect(resizeReported).toHaveBeenCalledTimes(1);
      document.documentElement.style.setProperty("--dock-resize-step", "16px");
      horizontal.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "ArrowLeft" }));
      const keyboardValueWrites = [horizontalValueWrites, verticalValueWrites].map((writes) =>
        writes.mock.calls.filter(([name]) => name === "aria-valuenow").length,
      );
      horizontalValueWrites.mockRestore();
      verticalValueWrites.mockRestore();
      const keyboardRoot = branch(api.toJSON().grid.root).data.map((child) => child.size ?? 0);
      expect(keyboardRoot[0]).toBeLessThan(pointerRoot[0]);
      // Keyboard resizing uses the pointer-end path, so each sash gets one value refresh.
      expect(keyboardValueWrites).toEqual(pointerValueWrites);
      expect(resizeReported).toHaveBeenCalledTimes(2);

      const initialVertical = branch(branch(api.toJSON().grid.root).data[2]!).data.map((child) => child.size ?? 0);
      const verticalHorizontalValueWrites = vi.spyOn(horizontal, "setAttribute");
      const verticalResizeValueWrites = vi.spyOn(vertical, "setAttribute");
      vertical.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "ArrowDown" }));
      const verticalKeyboardValueWrites = [verticalHorizontalValueWrites, verticalResizeValueWrites].map((writes) =>
        writes.mock.calls.filter(([name]) => name === "aria-valuenow").length,
      );
      verticalHorizontalValueWrites.mockRestore();
      verticalResizeValueWrites.mockRestore();
      const keyboardVertical = branch(branch(api.toJSON().grid.root).data[2]!).data.map((child) => child.size ?? 0);
      expect(keyboardVertical[0]).toBeGreaterThan(initialVertical[0]);
      expect(verticalKeyboardValueWrites).toEqual(pointerValueWrites);
      expect(resizeReported).toHaveBeenCalledTimes(3);
    } finally {
      detachSplitters();
      api.dispose();
      root.remove();
      if (oldStep) document.documentElement.style.setProperty("--dock-resize-step", oldStep);
      else document.documentElement.style.removeProperty("--dock-resize-step");
      if (oldResizeObserver === undefined) delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
      else globalThis.ResizeObserver = oldResizeObserver;
    }
  });

  it("keeps empty tab declarations but hides them and renormalizes the visible split", () => {
    const document = layoutDocument({
      node_type: "split",
      id: "root",
      direction: "row",
      children: [
        { weight: 1, node: { node_type: "tabs", id: "empty", panels: [] } },
        { weight: 3, node: { node_type: "tabs", id: "active", panels: [panel("item")] } },
      ],
    });
    const result = projectLayoutToDockview(document, 800, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    const children = branch(result.layout.grid.root).data;
    expect(children).toHaveLength(1);
    expect(children[0].size).toBe(800);
    expect((children[0].data as { id: string; views: string[] })).toMatchObject({ id: "active", views: ["item"] });
    expect(result.diagnostics).toEqual([]);
    expect((document.raw as { root: { children: Array<{ tabs: unknown[] }> } }).root.children[0].tabs).toEqual([]);
  });

  it("projects the built-in diagnostics panel to its workspace renderer", () => {
    const document = layoutDocument({
      node_type: "tabs",
      id: "root",
      panels: [panel("problems", "diagnostics")],
    });
    const result = projectLayoutToDockview(document, 800, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.layout.panels.problems.contentComponent).toBe("diagnostics");
    expect(result.diagnostics).toEqual([]);
  });

  it("captures resized weights against visible children while retaining an empty declaration", () => {
    const document = layoutDocument({
      node_type: "split",
      id: "root",
      direction: "row",
      children: [
        { weight: 2, node: { node_type: "tabs", id: "empty", panels: [] } },
        { weight: 1, node: { node_type: "tabs", id: "left", panels: [panel("item")] } },
        { weight: 1, node: { node_type: "tabs", id: "right", panels: [panel("entry")] } },
      ],
    });
    const projected = projectLayoutToDockview(document, 1000, 600);
    expect(projected.ok).toBe(true);
    if (!projected.ok) return;

    const snapshot = JSON.parse(JSON.stringify(projected.layout)) as SerializedDockview;
    const visible = branch(snapshot.grid.root).data;
    visible[0].size = 300;
    visible[1].size = 700;
    const captured = captureLayoutWeights(document, projected.layout, snapshot);
    expect(captured).toMatchObject({ ok: true, changed: true });
    if (!captured.ok) return;

    expect(captured.weights.root).toEqual({ left: expect.closeTo(0.3, 10), right: expect.closeTo(0.7, 10) });
  });

  it("inspects Dockview's serialized shape after a panel is moved to a group edge", () => {
    const layoutDoc = nestedLayout();
    const projection = projectLayoutToDockview(layoutDoc, 1000, 600);
    expect(projection.ok).toBe(true);
    if (!projection.ok) return;

    const oldResizeObserver = globalThis.ResizeObserver;
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    const root = document.createElement("div");
    document.body.append(root);
    Object.defineProperties(root, {
      clientWidth: { configurable: true, value: 1000 },
      clientHeight: { configurable: true, value: 600 },
    });
    const api = createDockview(root, {
      proportionalLayout: true,
      createComponent: () => ({ element: document.createElement("div"), init() {}, dispose() {} }),
    });
    try {
      api.fromJSON(projection.layout, { reuseExistingPanels: false });
      api.layout(1000, 600);
      const sourcePanel = api.getPanel("item");
      const targetGroup = api.getGroup("middle");
      if (!sourcePanel || !targetGroup) throw new Error("Dockview did not restore the declared source and target groups.");
      sourcePanel.api.moveTo({ group: targetGroup as typeof sourcePanel.api.group, position: "bottom" });
      const capture = captureLayoutPanelMoves(layoutDoc, projection.layout, api.toJSON());
      expect(capture).toMatchObject({ ok: true, changed: true });
    } finally {
      api.dispose();
      root.remove();
      if (oldResizeObserver === undefined) delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
      else globalThis.ResizeObserver = oldResizeObserver;
    }
  });

  it("uses equal shares when none are valid and the mean of valid siblings otherwise", () => {
    const allInvalid = layoutDocument({
      node_type: "split",
      id: "root",
      direction: "row",
      children: [
        { weight: null, node: { node_type: "tabs", id: "left", panels: [panel("item")] } },
        { weight: null, node: { node_type: "tabs", id: "right", panels: [panel("entry")] } },
      ],
    }, [{ path: "/root/children/0/weight", code: "layout_weight_invalid", message: "Invalid weight." }]);
    const equalResult = projectLayoutToDockview(allInvalid, 800, 600);
    expect(equalResult.ok).toBe(true);
    if (equalResult.ok) {
      expect(branch(equalResult.layout.grid.root).data.map((child) => child.size)).toEqual([400, 400]);
      expect(equalResult.diagnostics).toEqual(allInvalid.diagnostics);
    }

    const mixed = layoutDocument({
      node_type: "split",
      id: "root",
      direction: "row",
      children: [
        { weight: 0.2, node: { node_type: "tabs", id: "left", panels: [panel("item")] } },
        { weight: 0.3, node: { node_type: "tabs", id: "middle", panels: [panel("entry")] } },
        { weight: null, node: { node_type: "tabs", id: "right", panels: [panel("owner")] } },
        { weight: null, node: { node_type: "tabs", id: "bottom", panels: [panel("status")] } },
      ],
    }, [
      { path: "/root/children/2/weight", code: "layout_weight_invalid", message: "Invalid weight." },
      { path: "/root/children/3/weight", code: "layout_weight_invalid", message: "Invalid weight." },
    ]);
    const mixedResult = projectLayoutToDockview(mixed, 1000, 600);
    expect(mixedResult.ok).toBe(true);
    if (!mixedResult.ok) return;

    const mixedChildren = branch(mixedResult.layout.grid.root).data;
    expect(mixedChildren.map((child) => child.size)).toEqual([200, 300, 250, 250]);
    expect(mixedResult.diagnostics).toEqual(mixed.diagnostics);

    expect((mixed.raw as { root: { weights: Array<number | null> } }).root.weights).toEqual([0.2, 0.3, null, null]);
    expect(captureLayoutWeights(mixed, mixedResult.layout, mixedResult.layout)).toEqual({
      ok: true,
      changed: false,
      weights: {},
    });

    const resized = JSON.parse(JSON.stringify(mixedResult.layout)) as SerializedDockview;
    const resizedChildren = branch(resized.grid.root).data;
    resizedChildren[0].size = 400;
    resizedChildren[1].size = 300;
    resizedChildren[2].size = 150;
    resizedChildren[3].size = 150;
    const captured = captureLayoutWeights(mixed, mixedResult.layout, resized);
    expect(captured).toMatchObject({ ok: true, changed: true });
    if (!captured.ok) return;
    expect(captured.weights.root).toEqual({
      left: expect.closeTo(0.4, 10),
      middle: expect.closeTo(0.3, 10),
      right: expect.closeTo(0.15, 10),
      bottom: expect.closeTo(0.15, 10),
    });
  });

  it("projects single tab roots and unknown entries as readable placeholders", () => {
    const doc = layoutDocument({
      node_type: "tabs",
      id: "root",
      panels: [
        panel("item"),
        { kind: "placeholder", id: null, name: null, message: "Required members are missing.", raw: {} },
        panel("layout_placeholder_1"),
      ],
    });
    const result = projectLayoutToDockview(doc, 800, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    expect(branch(result.layout.grid.root).data.map((child) => child.type)).toEqual(["leaf"]);
    expect(branch(result.layout.grid.root).data[0]!.data).toMatchObject({ id: "root", views: ["item", "layout_placeholder_2", "layout_placeholder_1"] });
    expect(result.layout.panels.layout_placeholder_2).toMatchObject({
      contentComponent: "layout-placeholder",
      params: { message: "Required members are missing." },
    });
    expect(result.layout.panels.layout_placeholder_1).toMatchObject({ contentComponent: "note" });
    expect(result.diagnostics).toContainEqual(expect.objectContaining({ code: "layout_panel_placeholder" }));

    const unknownNode = layoutDocument({
      node_type: "placeholder",
      id: "future",
      type_name: "future",
      message: "This node type is not supported.",
      raw: { type: "future" },
    });
    const unknownResult = projectLayoutToDockview(unknownNode, 800, 600);
    expect(unknownResult.ok).toBe(true);
    if (unknownResult.ok) {
      expect(unknownResult.layout.panels.layout_placeholder_1).toMatchObject({
        contentComponent: "layout-placeholder",
        params: { message: "This node type is not supported." },
      });
    }
  });

  it("restores the projected recursive tree through Dockview", () => {
    const result = projectLayoutToDockview(nestedLayout(), 1000, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    const oldResizeObserver = globalThis.ResizeObserver;
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    const root = document.createElement("div");
    const reopenedRoot = document.createElement("div");
    document.body.append(root);
    document.body.append(reopenedRoot);
    Object.defineProperties(root, {
      clientWidth: { configurable: true, value: 1000 },
      clientHeight: { configurable: true, value: 600 },
    });
    Object.defineProperties(reopenedRoot, {
      clientWidth: { configurable: true, value: 1200 },
      clientHeight: { configurable: true, value: 800 },
    });
    const api = createDockview(root, {
      proportionalLayout: true,
      createComponent: ({ name }) => ({
        element: Object.assign(document.createElement("div"), { textContent: name }),
        init() {},
        dispose() {},
      }),
    });
    const reopenedApi = createDockview(reopenedRoot, {
      proportionalLayout: true,
      createComponent: ({ name }) => ({
        element: Object.assign(document.createElement("div"), { textContent: name }),
        init() {},
        dispose() {},
      }),
    });

    try {
      api.fromJSON(result.layout, { reuseExistingPanels: false });
      api.layout(1200, 800);
      expect(api.getPanel("item")).toBeDefined();
      expect(api.getPanel("entry")).toBeDefined();
      expect(api.getPanel("owner")).toBeDefined();
      expect(api.getPanel("status")).toBeDefined();
      const restored = api.toJSON() as SerializedDockview;
      expect(restored.grid.orientation).toBe(Orientation.HORIZONTAL);
      expect(branch(restored.grid.root).data.map((child) => child.size)).toEqual([600, 150, 450]);

      const restartedProjection = projectLayoutToDockview(nestedLayout(), 1200, 800);
      expect(restartedProjection.ok).toBe(true);
      if (!restartedProjection.ok) return;
      reopenedApi.fromJSON(restartedProjection.layout, { reuseExistingPanels: false });
      reopenedApi.layout(1200, 800);
      const reopened = reopenedApi.toJSON() as SerializedDockview;
      const reopenedRootBranch = branch(reopened.grid.root);
      expect(reopenedRootBranch.data.map((child) => child.size)).toEqual([600, 150, 450]);
      expect(branch(reopenedRootBranch.data[2]).data.map((child) => child.size)).toEqual([600, 200]);
    } finally {
      api.dispose();
      reopenedApi.dispose();
      root.remove();
      reopenedRoot.remove();
      if (oldResizeObserver === undefined) delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
      else globalThis.ResizeObserver = oldResizeObserver;
    }
  });

  it("captures changed split ratios while preserving the retained JSON members", () => {
    const doc = nestedLayout();
    const raw = doc.raw as { future_root?: unknown; root: Record<string, unknown> };
    raw.future_root = "keep";
    raw.root.future_node = "keep";
    const rootChildren = raw.root.children as Record<string, unknown>[];
    rootChildren[0].future_child = "keep";
    rootChildren[1].future_child = "keep";
    const innerNode = rootChildren[1];
    innerNode.future_nested = "keep";
    const beforeResize = JSON.stringify(doc.raw);

    const projection = projectLayoutToDockview(doc, 1000, 600);
    expect(projection.ok).toBe(true);
    if (!projection.ok) return;

    const oldResizeObserver = globalThis.ResizeObserver;
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    const root = document.createElement("div");
    document.body.append(root);
    Object.defineProperties(root, {
      clientWidth: { configurable: true, value: 1000 },
      clientHeight: { configurable: true, value: 600 },
    });
    const api = createDockview(root, {
      proportionalLayout: true,
      createComponent: () => ({ element: document.createElement("div"), init() {}, dispose() {} }),
    });

    try {
      api.fromJSON(projection.layout, { reuseExistingPanels: false });
      api.layout(1000, 600);
      const unchanged = captureLayoutWeights(doc, projection.layout, api.toJSON() as SerializedDockview);
      expect(unchanged).toEqual({ ok: true, changed: false, weights: {} });

      api.getPanel("item")!.group.api.setSize({ width: 600 });
      const captured = captureLayoutWeights(doc, projection.layout, api.toJSON() as SerializedDockview);
      expect(captured.ok).toBe(true);
      if (!captured.ok) return;
      expect(captured.changed).toBe(true);
      expect(captured.weights.root).toEqual({ left: expect.closeTo(0.6, 10), "inner-row": expect.closeTo(0.4, 10) });
      expect(captured.weights["inner-row"]).toEqual({ middle: expect.closeTo(0.3125, 10), "right-stack": expect.closeTo(0.6875, 10) });
      expect(JSON.stringify(doc.raw)).toBe(beforeResize);

      const changedStructure = api.toJSON() as SerializedDockview;
      (changedStructure.grid.root as unknown as { data: Array<{ data: { id: string } }> }).data[0].data.id = "moved-group";
      expect(captureLayoutWeights(doc, projection.layout, changedStructure)).toMatchObject({
        ok: false,
        diagnostic: { code: "layout_snapshot_mismatch" },
      });

      const snapshot = api.toJSON() as SerializedDockview;
      const snapshotRoot = snapshot.grid.root as unknown as { data: Array<{ data?: Array<{ size: number }> }> };
      snapshotRoot.data[2].data![1].size = 0;
      expect(captureLayoutWeights(doc, projection.layout, snapshot)).toMatchObject({
        ok: false,
        diagnostic: { code: "layout_snapshot_size_invalid" },
      });
      expect(JSON.stringify(doc.raw)).toBe(beforeResize);
      expect(captureLayoutWeights({ ...doc, read_only: true }, projection.layout, api.toJSON() as SerializedDockview).ok).toBe(true);
    } finally {
      api.dispose();
      root.remove();
      if (oldResizeObserver === undefined) delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
      else globalThis.ResizeObserver = oldResizeObserver;
    }
  });
});

describe("layouts with a lone tab group", () => {
  it("restores the fallback layout into real Dockview and reads it back", () => {
    const oldResizeObserver = globalThis.ResizeObserver;
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;

    try {
      const fallback: LayoutDocument = { ...fallbackLayoutDocument(0.2), read_only: false, raw: fallbackLayoutRaw() };
      // Wide enough that its strip needs no kept width: real Dockview draws no space under 100.
      const areas = projectLayoutAreas(fallback, 4000, 800);
      if (!areas.ok || !areas.main) throw new Error("The fallback layout did not project.");
      const all = [{ id: "root", layout: areas.main }, ...areas.docks.map((area) => ({ id: area.dock.id, layout: area.layout }))];
      expect(all.map((area) => area.id)).toEqual(["root", "left"]);
      for (const { id, layout } of all) {
        const api = createDockview(document.createElement("div"), {
          createComponent: () => ({ element: document.createElement("div"), init() {}, dispose() {} }),
        });
        api.fromJSON(layout);
        api.layout(layout.grid.width, layout.grid.height);
        const snapshot = api.toJSON();
        expect(captureLayoutWeights(fallback, layout, snapshot, id)).toMatchObject({ ok: true, changed: false });
        expect(captureLayoutPanelMoves(fallback, layout, snapshot, id)).toMatchObject({ ok: true });
        api.dispose();
      }
    } finally {
      globalThis.ResizeObserver = oldResizeObserver;
    }
  });
});
