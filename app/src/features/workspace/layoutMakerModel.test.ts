import { describe, expect, it } from "vitest";
import { PANEL_KINDS, dropEdit, EMPTY_PANEL_FIELDS, makerOutline, moveTargets, nearestKey, newPanel, panelDescriptor, saveSizeEdits, VIEW_SOURCES, viewSources } from "./layoutMakerModel";
import type { LayoutDocument, LayoutNode } from "../../host";

const raw = {
  format: 2,
  id: "main",
  root: {
    type: "row",
    children: [
      { tabs: [{ id: "a", kind: "list", name: "Alpha" }, { id: "b", kind: "editor" }] },
      { tabs: [{ id: "c", kind: "table" }] },
    ],
  },
};

describe("layout maker model", () => {
  it("labels panels with their name and kind", () => {
    const labels = JSON.stringify(makerOutline(raw));
    expect(labels).toContain("Alpha (list)");
    expect(labels).toContain("Editor (editor)");
  });

  it("builds panel fields from the kind descriptor and refuses what the reader would reject", () => {
    expect(panelDescriptor("canvas").view).toBe(true);
    expect(PANEL_KINDS).not.toContain("graph");
    expect(panelDescriptor("diagnostics").followFocus).toBe(false);
    expect(newPanel("canvas", EMPTY_PANEL_FIELDS).ok).toBe(false);
    expect(newPanel("canvas", { ...EMPTY_PANEL_FIELDS, view: "item" })).toEqual({ ok: true, panel: { kind: "canvas", view: "item" } });
    expect(newPanel("list", EMPTY_PANEL_FIELDS).ok).toBe(false);
    expect(newPanel("list", { ...EMPTY_PANEL_FIELDS, sourceMode: "folder", sourceValue: "Alpha" })).toEqual({
      ok: true,
      panel: { kind: "list", source: { folder: "Alpha" } },
    });
    expect(newPanel("editor", { ...EMPTY_PANEL_FIELDS, followFocus: true, name: " Entry " })).toEqual({
      ok: true,
      panel: { kind: "editor", name: "Entry", follow_focus: true },
    });
    expect(newPanel("nothing", EMPTY_PANEL_FIELDS).ok).toBe(false);
  });

  it("takes a board panel's items from a saved view only, which says what to group by", () => {
    expect(viewSources("board")).toEqual(["view"]);
    expect(viewSources("list")).toEqual(VIEW_SOURCES);
    for (const sourceMode of ["folder", "tag", "schema", "expression", "focus"] as const) {
      expect(newPanel("board", { ...EMPTY_PANEL_FIELDS, sourceMode, sourceValue: "Alpha" })).toEqual({
        ok: false,
        reason: "A board panel needs a saved view, which says what to group by.",
      });
    }
    expect(newPanel("board", { ...EMPTY_PANEL_FIELDS, sourceMode: "view", sourceValue: "item" })).toEqual({
      ok: true,
      panel: { kind: "board", source: { view: "item" } },
    });
  });

  it("turns a drop into a core move, and refuses a drop into itself", () => {
    const outline = makerOutline(raw);
    expect(dropEdit(raw, outline, "root/node/children/0/tabs/1", "root/node/children/1/tabs/0")).toMatchObject({
      op: "move_node",
      node: ["root", "children", 0, "tabs", 1],
      destination: ["root", "children", 1, "tabs"],
      index: 0,
    });
    expect(dropEdit(raw, outline, "root/node/children/0", "root/node/children/0/tabs/0")).toBeNull();
    expect(moveTargets(raw, outline, "root/node/children/0/tabs/0").length).toBeGreaterThan(0);
  });

  it("keeps a selection that still exists and walks up from one that does not", () => {
    const outline = makerOutline(raw);
    expect(nearestKey(outline, "root/node/children/1/tabs/0")).toBe("root/node/children/1/tabs/0");
    expect(nearestKey(outline, "root/node/children/1/tabs/9")).toBe("root/node/children/1");
  });

  it("saves device sizes as one resize per split", () => {
    const tabs = (id: string): LayoutNode => ({ node_type: "tabs", id, panels: [{ id: `${id}-p` } as never] });
    const document = {
      spec: {
        root: {
          node_type: "split", direction: "row",
          id: "split",
          children: [{ node: tabs("x"), weight: 1 }, { node: tabs("y"), weight: 1 }],
        },
      },
    } as unknown as LayoutDocument;
    expect(saveSizeEdits(document, { split: { x: 3, y: 1 } })).toEqual([{ op: "resize_split", node: ["root"], weights: [3, 1] }]);
    expect(saveSizeEdits(document, {})).toEqual([]);
  });
});
