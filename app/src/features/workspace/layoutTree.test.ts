import { describe, expect, it } from "vitest";
import { layoutOutline, removeLayoutPanel } from "./layoutTree";

describe("layout JSON outline", () => {
  it("shows the root, nested splits, tab groups, panels, and docks in declaration order", () => {
    const outline = layoutOutline({
      root: {
        id: "root-node",
        type: "split",
        direction: "row",
        children: [
          { weight: 1, node: { id: "group-a", type: "tabs", panels: [{ id: "item", name: "Alpha", kind: "list" }] } },
          { weight: 2, node: { id: "group-b", type: "tabs", panels: [{ id: "entry", name: "Bravo", kind: "table" }] } },
        ],
      },
      docks: [{ id: "dock-alpha", side: "left", root: { id: "dock-group", type: "tabs", panels: [] } }],
    });

    expect(outline).toMatchObject([
      {
        key: "root",
        label: "Root",
        children: [{
          key: "root/node",
          label: "Split (row)",
          children: [
            {
              key: "root/node/children/0",
              label: "Tab group",
              children: [{ key: "root/node/children/0/panels/0", label: "Alpha (list)", children: [] }],
            },
            {
              key: "root/node/children/1",
              label: "Tab group",
              children: [{ key: "root/node/children/1/panels/0", label: "Bravo (table)", children: [] }],
            },
          ],
        }],
      },
      {
        key: "docks/0",
        label: "Dock: dock-alpha",
        children: [{ key: "docks/0/root", label: "Tab group", children: [] }],
      },
    ]);
  });

  it("keeps an unknown node visible and returns no tree for non-object JSON", () => {
    expect(layoutOutline({ root: { type: "future-node" } })[0]?.children[0]?.label).toBe("Unknown node (future-node)");
    expect(layoutOutline(null)).toEqual([]);
    expect(layoutOutline([])).toEqual([]);
  });

  it("removes only the selected panel and retains its unknown siblings and parent", () => {
    const raw = {
      format: 1,
      id: "Alpha",
      root: {
        id: "root",
        type: "tabs",
        panels: [
          { id: "item", name: "Alpha", kind: "list", extension: { keep: true } },
          { id: "entry", name: "Bravo", kind: "table" },
        ],
      },
      future_member: { keep: true },
    };
    const result = removeLayoutPanel(raw, "root/node/panels/1");

    expect(result?.parentKey).toBe("root/node");
    expect(result?.raw).toMatchObject({
      root: { panels: [{ id: "item", extension: { keep: true } }] },
      future_member: { keep: true },
    });
    expect(raw.root.panels).toHaveLength(2);
    expect(removeLayoutPanel(raw, "root")).toBeNull();
  });
});
