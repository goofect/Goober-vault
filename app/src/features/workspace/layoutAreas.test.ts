import { describe, expect, it } from "vitest";
import type { LayoutDock, LayoutDocument, LayoutNode, LayoutPanelEntry } from "../../host";
import { projectLayoutAreas } from "./layoutProjection";

function panel(id: string): LayoutPanelEntry {
  return {
    id,
    name: id,
    kind: "list",
    source: { folder: "/" },
    follow_focus: false,
    raw: { id, name: id, kind: "list", source: { folder: "/" } },
  };
}

function tabs(id: string, panelIds: string[]): LayoutNode {
  return { node_type: "tabs", id, panels: panelIds.map(panel) };
}

function dock(id: string, side: LayoutDock["side"], size: number, root: LayoutNode): LayoutDock {
  return { id, side, size, strip: "folded", hidden: false, root };
}

function document(docks: LayoutDock[]): LayoutDocument {
  const root = tabs("main-tabs", ["item"]);
  return {
    spec: { format: 2, id: "main", name: null, root, docks },
    hash: "hash",
    read_only: false,
    diagnostics: [],
    raw: { format: 2, id: "main", root: {}, docks: {} },
  };
}

describe("D86 dock area projection", () => {
  it("keeps edge dock trees separate and allocates center dimensions after side and top docks", () => {
    const source = document([
      dock("dock-left", "left", 0.2, tabs("left-tabs", ["entry"])),
      dock("dock-right", "right", 0.1, tabs("right-tabs", ["owner"])),
      dock("dock-top", "top", 0.1, tabs("top-tabs", ["topic"])),
      dock("dock-bottom", "bottom", 0.2, tabs("bottom-tabs", ["status"])),
    ]);

    const result = projectLayoutAreas(source, 1200, 800);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    expect(result.main).not.toBeNull();
    if (!result.main) return;
    expect(result.main.grid).toMatchObject({ width: 840, height: 560 });
    expect(result.main.panels.item).toBeDefined();
    expect(result.docks.map(({ dock: item }) => item.id)).toEqual([
      "dock-left", "dock-right", "dock-top", "dock-bottom",
    ]);
    expect(result.docks.map(({ dock: item, layout }) => [item.side, layout.grid.width, layout.grid.height])).toEqual([
      ["left", 240, 800],
      ["right", 120, 800],
      ["top", 840, 80],
      ["bottom", 840, 160],
    ]);
    expect(result.docks.flatMap(({ layout }) => Object.keys(layout.panels)).sort()).toEqual([
      "entry", "owner", "status", "topic",
    ]);
  });

  it("keeps a repeated panel ID in one area as an unavailable placeholder", () => {
    const result = projectLayoutAreas(document([
      dock("dock-left", "left", 0.2, tabs("left-tabs", ["item"])),
    ]), 1000, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    expect(result.main).not.toBeNull();
    if (!result.main) return;
    expect(result.main.panels.item).toBeDefined();
    expect(result.docks[0].layout.panels.item).toBeUndefined();
    expect(Object.keys(result.docks[0].layout.panels)).toHaveLength(1);
    expect(result.diagnostics).toContainEqual(expect.objectContaining({ code: "layout_panel_id_duplicate" }));
  });

  it("hides an empty dock with a diagnostic without disturbing the main area", () => {
    const result = projectLayoutAreas(document([
      dock("dock-empty", "left", 0.2, { node_type: "tabs", id: "empty", panels: [] }),
    ]), 1000, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    expect(result.main).not.toBeNull();
    if (!result.main) return;
    expect(result.main.grid).toMatchObject({ width: 1000, height: 600 });
    expect(result.docks).toEqual([]);
    expect(result.diagnostics).toContainEqual(expect.objectContaining({ code: "layout_dock_empty" }));
  });

  it("does not project or mount a hidden dock and gives its space to the center", () => {
    const hiddenLeft = { ...dock("dock-left", "left", 0.2, tabs("left-tabs", ["entry"])), hidden: true };
    const result = projectLayoutAreas(document([
      hiddenLeft,
      dock("dock-right", "right", 0.1, tabs("right-tabs", ["owner"])),
    ]), 1000, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    expect(result.docks.map(({ dock: item }) => item.id)).toEqual(["dock-right"]);
    expect(result.main?.grid.width).toBe(900);
    expect(result.docks.flatMap(({ layout }) => Object.keys(layout.panels))).not.toContain("entry");
    expect(result.diagnostics).not.toContainEqual(expect.objectContaining({ code: "layout_dock_empty" }));
  });

  it("hides an empty dock with a diagnostic without disturbing the main area", () => {
    const result = projectLayoutAreas(document([
      dock("dock-empty", "left", 0.2, { node_type: "tabs", id: "empty", panels: [] }),
    ]), 1000, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    expect(result.main).not.toBeNull();
    if (!result.main) return;
    expect(result.main.grid).toMatchObject({ width: 1000, height: 600 });
    expect(result.docks).toEqual([]);
    expect(result.diagnostics).toContainEqual(expect.objectContaining({ code: "layout_dock_empty" }));
  });

  it("does not project or mount a hidden dock and gives its space to the center", () => {
    const hiddenLeft = { ...dock("dock-left", "left", 0.2, tabs("left-tabs", ["entry"])), hidden: true };
    const result = projectLayoutAreas(document([
      hiddenLeft,
      dock("dock-right", "right", 0.1, tabs("right-tabs", ["owner"])),
    ]), 1000, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    expect(result.docks.map(({ dock: item }) => item.id)).toEqual(["dock-right"]);
    expect(result.main?.grid.width).toBe(900);
    expect(result.docks.flatMap(({ layout }) => Object.keys(layout.panels))).not.toContain("entry");
    expect(result.diagnostics).not.toContainEqual(expect.objectContaining({ code: "layout_dock_empty" }));
  });

  it("keeps a valid empty root active when a declared dock has visible panels", () => {
    const source = document([dock("dock-left", "left", 0.2, tabs("dock-tabs", ["entry"]))]);
    source.spec.root = { node_type: "tabs", id: "main-tabs", panels: [] };

    const result = projectLayoutAreas(source, 1000, 600);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    expect(result.main).toBeNull();
    expect(result.docks.map(({ dock: item }) => item.id)).toEqual(["dock-left"]);
  });

  it("falls back when the root and every dock have no visible panels", () => {
    const source = document([dock("dock-empty", "left", 0.2, tabs("empty-dock", []))]);
    source.spec.root = { node_type: "tabs", id: "main-tabs", panels: [] };

    const result = projectLayoutAreas(source, 1000, 600);
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.diagnostic.code).toBe("layout_root_empty");
  });

  it("rejects missing or structurally invalid roots even when docks have panels", () => {
    const roots: unknown[] = [
      null,
      { node_type: "split", id: "invalid-root", direction: "diagonal", children: [] },
    ];
    for (const root of roots) {
      const source = document([dock("dock-left", "left", 0.2, tabs("dock-tabs", ["entry"]))]);
      (source.spec as unknown as { root: unknown }).root = root;

      const result = projectLayoutAreas(source, 1000, 600);
      expect(result.ok).toBe(false);
      if (result.ok) continue;
      expect(result.diagnostic.code).toBe("layout_root_invalid");
    }
  });
});

describe("floating pieces", () => {
  const place = { x: 8, y: 12, width: 240, height: 160, anchor: "bottom-right" as const, bare: false };

  it("projects each piece apart from the spaces, and leaves the spaces their room", () => {
    const source = document([]);
    source.spec.floating = [
      { place, root: tabs("piece-tabs", ["entry", "owner"]) },
      { place, root: tabs("empty-tabs", []) },
    ];

    const result = projectLayoutAreas(source, 1000, 600, { "piece-tabs": "owner" });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.main?.grid).toMatchObject({ width: 1000, height: 600 });
    expect(result.floating.map((piece) => [piece.id, piece.active, piece.tabs.map((tab) => tab.id)])).toEqual([
      ["piece-tabs", "owner", ["entry", "owner"]],
    ]);
  });

  it("shows a layout that has nothing but floating pieces", () => {
    const source = document([]);
    source.spec.root = tabs("main-tabs", []);
    source.spec.floating = [{ place, root: tabs("piece-tabs", ["entry"]) }];

    const result = projectLayoutAreas(source, 1000, 600);
    expect(result).toMatchObject({ ok: true, main: null, floating: [{ id: "piece-tabs" }] });
  });
});
