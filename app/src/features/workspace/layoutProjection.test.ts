// @vitest-environment jsdom
import { createDockview, Orientation, type SerializedDockview, type SerializedGridObject } from "dockview";
import { describe, expect, it } from "vitest";
import type { LayoutDocument, LayoutNode, LayoutPanelEntry } from "../../host";
import { projectLayoutToDockview } from "./layoutProjection";

function panel(id: string, kind = "note"): LayoutPanelEntry {
  return {
    entry_type: "panel",
    id,
    name: id,
    kind,
    source: "focus",
    scope: "follows_focus",
    raw: { id, name: id, kind, source: "focus", scope: "follows_focus" },
  };
}

function layoutDocument(root: LayoutNode, diagnostics: LayoutDocument["diagnostics"] = []): LayoutDocument {
  return {
    spec: { format: 1, id: "main", name: null, root },
    hash: "hash",
    read_only: false,
    diagnostics,
    raw: {},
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

  it("uses equal shares when every weight is invalid and reports mixed weights as decision-needed", () => {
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
        { weight: 2, node: { node_type: "tabs", id: "left", panels: [panel("item")] } },
        { weight: null, node: { node_type: "tabs", id: "right", panels: [panel("entry")] } },
      ],
    });
    const mixedResult = projectLayoutToDockview(mixed, 800, 600);
    expect(mixedResult).toMatchObject({
      ok: false,
      diagnostic: { code: "layout_weight_decision_required", path: "/root/children" },
    });
  });

  it("projects single tab roots and unknown entries as readable placeholders", () => {
    const doc = layoutDocument({
      node_type: "tabs",
      id: "root",
      panels: [
        panel("item"),
        { entry_type: "placeholder", id: null, name: null, message: "Required members are missing.", raw: {} },
        panel("layout_placeholder_1"),
      ],
    });
    const result = projectLayoutToDockview(doc, 800, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    expect(result.layout.grid.root.type).toBe("leaf");
    expect(result.layout.grid.root.data).toMatchObject({ id: "root", views: ["item", "layout_placeholder_2", "layout_placeholder_1"] });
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
});
