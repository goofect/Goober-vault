import { describe, expect, it } from "vitest";
import { layoutOutline, removeLayoutPanel } from "./layoutTree";

describe("layout JSON outline", () => {
  it("shows row and column containers, tab groups, panels, and side docks in declaration order", () => {
    const outline = layoutOutline({
      root: {
        type: "row",
        weights: [1, 2],
        children: [
          { tabs: [{ id: "item", name: "Alpha", kind: "list" }] },
          {
            type: "column",
            weights: [1],
            children: [{ tabs: [{ id: "entry", name: "Bravo", kind: "table" }] }],
          },
        ],
      },
      docks: { left: { tabs: [] } },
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
              children: [{ key: "root/node/children/0/tabs/0", label: "Alpha (list)", children: [] }],
            },
            {
              key: "root/node/children/1",
              label: "Split (column)",
              children: [{
                key: "root/node/children/1/children/0",
                label: "Tab group",
                children: [{ key: "root/node/children/1/children/0/tabs/0", label: "Bravo (table)", children: [] }],
              }],
            },
          ],
        }],
      },
      {
        key: "docks/left",
        label: "Dock: left",
        children: [{ key: "docks/left/tabs", label: "Tab group", children: [] }],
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
      format: 2,
      id: "Alpha",
      root: {
        tabs: [
          { id: "item", name: "Alpha", kind: "list", extension: { keep: true } },
          { id: "entry", name: "Bravo", kind: "table" },
        ],
      },
      future_member: { keep: true },
    };
    const result = removeLayoutPanel(raw, "root/node/tabs/1");

    expect(result?.parentKey).toBe("root/node");
    expect(result?.raw).toMatchObject({
      root: { tabs: [{ id: "item", extension: { keep: true } }] },
      future_member: { keep: true },
    });
    expect(raw.root.tabs).toHaveLength(2);
    expect(removeLayoutPanel(raw, "root")).toBeNull();
  });
});
