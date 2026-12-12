import { Orientation, type SerializedDockview } from "dockview";
import { describe, expect, it } from "vitest";
import type { LayoutDocument, LayoutNode, LayoutPanelEntry } from "../../host";
import { projectLayoutToDockview } from "./layoutProjection";
import { captureLayoutPanelMoves, capturePanelMoveAcrossAreas, layoutMoveTargets } from "./layoutMovement";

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

function document(): LayoutDocument {
  const root: LayoutNode = {
    node_type: "split",
    id: "root",
    direction: "row",
    children: [
      { weight: 1, node: { node_type: "tabs", id: "left", panels: [panel("item"), panel("entry")] } },
      { weight: 2, node: { node_type: "tabs", id: "right", panels: [panel("owner"), panel("status")] } },
    ],
  };
  return {
    spec: { format: 1, id: "main", name: null, root, docks: [] },
    hash: "hash",
    read_only: false,
    diagnostics: [],
    raw: {
      format: 1,
      id: "main",
      root: {
        id: "root",
        type: "split",
        direction: "row",
        future_split: "keep",
        children: [
          {
            id: "left",
            type: "tabs",
            weight: 1,
            future_child: "keep",
            future_group: "keep",
            panels: [
              { id: "item", name: "item", kind: "list", source: { folder: "/" }, future_panel: "keep" },
              { id: "entry", name: "entry", kind: "list", source: { folder: "/" } },
            ],
          },
          {
            id: "right",
            type: "tabs",
            weight: 2,
            panels: [
              { id: "owner", name: "owner", kind: "list", source: { folder: "/" } },
              { id: "status", name: "status", kind: "list", source: { folder: "/" } },
            ],
          },
        ],
      },
    },
  };
}

function projected(source: LayoutDocument): SerializedDockview {
  const result = projectLayoutToDockview(source, 1000, 600);
  if (!result.ok) throw new Error(result.diagnostic.message);
  return result.layout;
}

function snapshot(groups: { id: string; views: string[] }[]): SerializedDockview {
  return {
    grid: {
      root: {
        type: "branch",
        size: 600,
        data: groups.map(({ id, views }, index) => ({
          type: "leaf" as const,
          size: index === 0 ? 400 : 600,
          data: { id, views },
        })),
      },
      width: 1000,
      height: 600,
      orientation: Orientation.HORIZONTAL,
    },
    panels: {},
  };
}

describe("layout panel movement capture", () => {
  it("moves a panel with an omitted authored ID using its synthesized runtime ID", () => {
    const panelId = "main:/root/panels/0:list";
    const source: LayoutDocument = {
      spec: {
        format: 1,
        id: "main",
        name: null,
        root: { node_type: "tabs", id: "root-tabs", panels: [{
          kind: "list", id: panelId, name: "List", source: { folder: "/" }, follow_focus: false, raw: { kind: "list", source: { folder: "/" } },
        }] },
        docks: [{
          id: "dock-left", side: "left", size: 0.2, strip: "folded",
          root: { node_type: "tabs", id: "dock-tabs", panels: [] },
        }],
      },
      hash: "hash",
      read_only: false,
      diagnostics: [],
      raw: {
        format: 1,
        id: "main",
        root: { id: "root-tabs", type: "tabs", panels: [{ kind: "list", source: { folder: "/" } }] },
        docks: [{ id: "dock-left", side: "left", size: 0.2, root: { id: "dock-tabs", type: "tabs", panels: [] } }],
      },
    };

    const result = capturePanelMoveAcrossAreas(source, panelId, "root", "dock-left", "dock-tabs");
    expect(result).toMatchObject({ ok: true, changed: true });
    if (!result.ok) return;
    const moved = result.raw as { root: { panels: unknown[] }; docks: Array<{ root: { panels: unknown[] } }> };
    expect(moved.root.panels).toEqual([]);
    expect(moved.docks[0].root.panels).toEqual([{ kind: "list", source: { folder: "/" }, id: panelId }]);
  });

  it("persists an omitted panel ID when it moves between tab groups", () => {
    const source = document();
    const raw = source.raw as { root: { children: Array<{ panels: Array<Record<string, unknown>> }> } };
    delete raw.root.children[0].panels[0].id;
    const captured = captureLayoutPanelMoves(source, projected(source), snapshot([
      { id: "left", views: ["entry"] },
      { id: "right", views: ["owner", "item", "status"] },
    ]));

    expect(captured).toMatchObject({ ok: true, changed: true });
    if (!captured.ok) return;
    const moved = captured.raw as typeof raw;
    expect(moved.root.children[0].panels.map((entry) => entry.id)).toEqual(["entry"]);
    expect(moved.root.children[1].panels.map((entry) => entry.id)).toEqual(["owner", "item", "status"]);
  });

  it("persists an omitted panel ID when its tab order changes", () => {
    const source = document();
    const raw = source.raw as { root: { children: Array<{ panels: Array<Record<string, unknown>> }> } };
    delete raw.root.children[0].panels[0].id;
    const captured = captureLayoutPanelMoves(source, projected(source), snapshot([
      { id: "left", views: ["entry", "item"] },
      { id: "right", views: ["owner", "status"] },
    ]));

    expect(captured).toMatchObject({ ok: true, changed: true });
    if (!captured.ok) return;
    const moved = captured.raw as typeof raw;
    expect(moved.root.children[0].panels.map((entry) => entry.id)).toEqual(["entry", "item"]);
  });

  it("writes panel moves and tab order while preserving unknown members", () => {
    const source = document();
    const captured = captureLayoutPanelMoves(source, projected(source), snapshot([
      { id: "left", views: ["entry"] },
      { id: "right", views: ["owner", "item", "status"] },
    ]));

    expect(captured.ok).toBe(true);
    if (!captured.ok) return;
    expect(captured.changed).toBe(true);
    const raw = captured.raw as { root: { future_split: string; children: Array<{ id: string; future_child?: string; future_group?: string; panels: Array<{ id: string; future_panel?: string }> }> } };
    expect(raw.root.future_split).toBe("keep");
    expect(raw.root.children[0].future_child).toBe("keep");
    expect(raw.root.children[0].future_group).toBe("keep");
    expect(raw.root.children[0].panels.map((entry) => entry.id)).toEqual(["entry"]);
    expect(raw.root.children[1].panels.map((entry) => entry.id)).toEqual(["owner", "item", "status"]);
    expect(raw.root.children[1].panels[1].future_panel).toBe("keep");
  });

  it("keeps an emptied tabs declaration with no panel entries", () => {
    const source = document();
    const captured = captureLayoutPanelMoves(source, projected(source), snapshot([
      { id: "left", views: [] },
      { id: "right", views: ["item", "entry", "owner", "status"] },
    ]));

    expect(captured.ok).toBe(true);
    if (!captured.ok) return;
    const raw = captured.raw as { root: { children: Array<{ id: string; future_group?: string; panels: unknown[] }> } };
    expect(raw.root.children[0]).toMatchObject({ id: "left", future_group: "keep", panels: [] });
    expect(raw.root.children[1].panels).toHaveLength(4);
  });

  it("captures a new tab group created by an edge move", () => {
    const source = document();
    const before = JSON.stringify(source.raw);
    const captured = captureLayoutPanelMoves(source, projected(source), snapshot([
      { id: "left", views: ["entry"] },
      { id: "right", views: ["owner", "status"] },
      { id: "new-group", views: ["item"] },
    ]));

    expect(captured.ok).toBe(true);
    if (!captured.ok) return;
    expect(captured.changed).toBe(true);
    const root = (captured.raw as { root: { children: Array<{ id: string; panels: Array<{ id: string }> }> } }).root;
    expect(root.children.map((child) => child.id)).toEqual(["left", "right", "new-group"]);
    expect(root.children[2].panels.map((entry) => entry.id)).toEqual(["item"]);
    expect(JSON.stringify(source.raw)).toBe(before);
  });

  it("rejects an undeclared panel in the runtime snapshot without changing the layout", () => {
    const source = document();
    const before = JSON.stringify(source.raw);
    const captured = captureLayoutPanelMoves(source, projected(source), snapshot([
      { id: "left", views: ["entry"] },
      { id: "right", views: ["owner", "status"] },
      { id: "new-group", views: ["item", "unknown"] },
    ]));

    expect(captured).toMatchObject({ ok: false, diagnostic: { code: "layout_move_snapshot_invalid" } });
    expect(JSON.stringify(source.raw)).toBe(before);
  });

  it("offers other non-empty tab groups in layout order", () => {
    const source = document();
    expect(layoutMoveTargets(source, "item")).toEqual([{ areaId: "root", groupId: "right", label: "Group 2" }]);
    expect(layoutMoveTargets(source, "unknown")).toEqual([]);
  });

  it("offers dock tab groups and moves a panel across areas without losing unknown members", () => {
    const source = document();
    source.spec.docks = [{
      id: "dock-right",
      side: "right",
      size: 0.2,
      strip: "folded",
      root: { node_type: "tabs", id: "dock-tabs", panels: [panel("dock-panel")] },
    }];
    const raw = source.raw as { root: { children: Array<{ panels: Array<Record<string, unknown>> }> }; docks: Array<Record<string, unknown>> };
    const sourcePanel = raw.root.children[0].panels[0];
    sourcePanel.future_panel = "keep";
    raw.docks = [{
      id: "dock-right",
      side: "right",
      size: 0.2,
      root: {
        id: "dock-tabs",
        type: "tabs",
        panels: [{ id: "dock-panel", name: "dock-panel", kind: "list", source: { folder: "/" } }],
      },
      future_dock: "keep",
    }];

    expect(layoutMoveTargets(source, "item")).toContainEqual({
      areaId: "dock-right",
      groupId: "dock-tabs",
      label: "dock-right · Group 1",
    });
    const moved = capturePanelMoveAcrossAreas(source, "item", "root", "dock-right", "dock-tabs");
    expect(moved.ok).toBe(true);
    if (!moved.ok) return;
    const result = moved.raw as typeof raw;
    expect(result.root.children[0].panels).toHaveLength(1);
    expect(result.docks[0].future_dock).toBe("keep");
    expect((result.docks[0].root as { panels: Array<Record<string, unknown>> }).panels.map((entry) => entry.id))
      .toEqual(["dock-panel", "item"]);
    expect((result.docks[0].root as { panels: Array<Record<string, unknown>> }).panels[1].future_panel).toBe("keep");
  });
});
