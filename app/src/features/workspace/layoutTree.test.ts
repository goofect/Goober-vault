import { describe, expect, it } from "vitest";
import {
  addLayoutNode,
  deleteLayoutNode,
  duplicateLayoutNode,
  indentLayoutNode,
  layoutOutline,
  layoutTreeCapabilities,
  moveLayoutNode,
  outdentLayoutNode,
  removeLayoutPanel,
} from "./layoutTree";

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

  it("withholds the structure instead of showing a partial outline past the nesting limit", () => {
    let node: unknown = { tabs: [] };
    for (let depth = 0; depth < 40; depth += 1) node = { type: "row", children: [node] };
    const raw = { root: node };

    expect(layoutOutline(raw)).toEqual([]);
    expect(layoutOutline({ root: { tabs: [] }, docks: { left: node } })).toEqual([]);
    expect(layoutTreeCapabilities(raw, "root")).toEqual({
      add: false,
      duplicate: false,
      moveUp: false,
      moveDown: false,
      indent: false,
      outdent: false,
      deleteNode: false,
      deletePanel: false,
    });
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

  it("adds a requested structural node under a split without inventing panels", () => {
    const raw = { root: { type: "row", children: [{ tabs: [] }] } };
    const result = addLayoutNode(raw, "root/node", "column");

    expect(result?.selectedKey).toBe("root/node/children/1");
    expect(result?.raw).toEqual({
      root: { type: "row", children: [{ tabs: [] }, { type: "column", children: [{ tabs: [] }] }] },
    });
    expect(raw.root.children).toHaveLength(1);
  });

  it("keeps finite weights when their total would overflow", () => {
    const raw = {
      root: {
        type: "row",
        weights: [Number.MAX_VALUE, Number.MAX_VALUE],
        children: [{ tabs: [] }, { tabs: [] }],
      },
    };
    const result = addLayoutNode(raw, "root/node", "tabs");
    const weights = (result?.raw as typeof raw).root.weights;

    expect(weights).toEqual([Number.MAX_VALUE, Number.MAX_VALUE, Number.MAX_VALUE]);
    expect(weights.every(Number.isFinite)).toBe(true);
  });

  it("duplicates a panel without reusing its explicit ID and retains its descriptor data", () => {
    const raw = {
      root: {
        type: "row",
        children: [{
          tabs: [{ id: "item", name: "Café 🌱", kind: "list", source: { view: "Alpha" }, extension: { label: "東京" } }],
        }],
      },
      future_member: { keep: true },
    };
    const result = duplicateLayoutNode(raw, "root/node/children/0/tabs/0");

    expect(result?.selectedKey).toBe("root/node/children/0/tabs/1");
    expect(result?.raw).toEqual({
      root: {
        type: "row",
        children: [{
          tabs: [
            { id: "item", name: "Café 🌱", kind: "list", source: { view: "Alpha" }, extension: { label: "東京" } },
            { name: "Café 🌱", kind: "list", source: { view: "Alpha" }, extension: { label: "東京" } },
          ],
        }],
      },
      future_member: { keep: true },
    });
    expect(raw.root.children[0].tabs).toHaveLength(1);
  });

  it("duplicates a split subtree without reusing nested panel IDs", () => {
    const raw = {
      root: {
        type: "row",
        weights: [2, 1],
        children: [
          { type: "column", weights: [1], children: [{ tabs: [{ id: "item", kind: "list" }] }] },
          { tabs: [] },
        ],
      },
    };
    const result = duplicateLayoutNode(raw, "root/node/children/0");

    expect(result?.selectedKey).toBe("root/node/children/1");
    expect((result?.raw as typeof raw).root.weights).toEqual([2, 2, 1]);
    expect((result?.raw as typeof raw).root.children[1]).toEqual({
      type: "column",
      weights: [1],
      children: [{ tabs: [{ kind: "list" }] }],
    });
    expect(raw.root.children[0]).toMatchObject({ children: [{ tabs: [{ id: "item" }] }] });
  });

  it("moves a node together with its split weight", () => {
    const raw = {
      root: {
        type: "row",
        weights: [2, 1],
        children: [{ tabs: [{ kind: "editor" }] }, { type: "column", children: [{ tabs: [] }] }],
      },
    };
    const result = moveLayoutNode(raw, "root/node/children/0", 1);

    expect(result?.selectedKey).toBe("root/node/children/1");
    expect(result?.raw).toEqual({
      root: {
        type: "row",
        weights: [1, 2],
        children: [{ type: "column", children: [{ tabs: [] }] }, { tabs: [{ kind: "editor" }] }],
      },
    });
  });

  it("indents into the previous split and outdents while retaining proportional weights", () => {
    const raw = {
      root: {
        type: "row",
        weights: [3, 1],
        children: [
          { type: "column", weights: [1, 1], children: [{ tabs: [] }, { tabs: [] }] },
          { tabs: [{ kind: "editor" }] },
        ],
      },
    };
    const indented = indentLayoutNode(raw, "root/node/children/1");

    expect(indented?.selectedKey).toBe("root/node/children/0/children/2");
    expect(indented?.raw).toEqual({
      root: {
        type: "row",
        weights: [3],
        children: [{
          type: "column",
          weights: [1, 1, 1],
          children: [{ tabs: [] }, { tabs: [] }, { tabs: [{ kind: "editor" }] }],
        }],
      },
    });

    const outdented = outdentLayoutNode(indented?.raw, indented?.selectedKey ?? "");
    expect(outdented?.selectedKey).toBe("root/node/children/1");
    expect(outdented?.raw).toEqual({
      root: {
        type: "row",
        weights: [2, 1],
        children: [
          { type: "column", weights: [1, 1], children: [{ tabs: [] }, { tabs: [] }] },
          { tabs: [{ kind: "editor" }] },
        ],
      },
    });
  });

  it("outdents a split's only child by replacing the empty wrapper", () => {
    const raw = {
      root: {
        type: "row",
        weights: [3, 1],
        children: [
          { type: "column", weights: [1], children: [{ tabs: [{ id: "item", kind: "list" }] }] },
          { tabs: [] },
        ],
      },
    };
    const result = outdentLayoutNode(raw, "root/node/children/0/children/0");

    expect(result?.selectedKey).toBe("root/node/children/0");
    expect((result?.raw as typeof raw).root.weights).toEqual([3, 1]);
    expect((result?.raw as typeof raw).root.children[0]).toEqual({ tabs: [{ id: "item", kind: "list" }] });
    expect(raw.root.children[0].type).toBe("column");
  });

  it("keeps outdent unavailable for the only child of a split with unknown members", () => {
    const raw = {
      root: {
        type: "row",
        children: [
          { type: "column", future_member: { keep: true }, children: [{ tabs: [] }] },
          { tabs: [] },
        ],
      },
    };
    const key = "root/node/children/0/children/0";

    expect(layoutTreeCapabilities(raw, key).outdent).toBe(false);
    expect(outdentLayoutNode(raw, key)).toBeNull();
  });

  it("computes outdent proportions without overflowing large finite weights", () => {
    const raw = {
      root: {
        type: "row",
        weights: [4, 1],
        children: [
          {
            type: "column",
            weights: [Number.MAX_VALUE, Number.MAX_VALUE / 3],
            children: [{ tabs: [] }, { tabs: [] }],
          },
          { tabs: [] },
        ],
      },
    };
    const result = outdentLayoutNode(raw, "root/node/children/0/children/0");

    const weights = (result?.raw as typeof raw).root.weights;
    expect(weights[0]).toBeCloseTo(1);
    expect(weights[1]).toBeCloseTo(3);
    expect(weights[2]).toBe(1);
    expect((result?.raw as typeof raw).root.children[0]).toEqual({
      type: "column",
      weights: [Number.MAX_VALUE / 3],
      children: [{ tabs: [] }],
    });
  });

  it("deletes a non-panel node with its weight and protects the root and panel leaves", () => {
    const raw = {
      root: {
        type: "row",
        weights: [1, 3],
        children: [{ tabs: [] }, { tabs: [{ kind: "editor" }] }],
      },
    };
    const result = deleteLayoutNode(raw, "root/node/children/0");

    expect(result?.selectedKey).toBe("root/node");
    expect(result?.raw).toEqual({ root: { type: "row", weights: [3], children: [{ tabs: [{ kind: "editor" }] }] } });
    expect(deleteLayoutNode(raw, "root/node")).toBeNull();
    expect(deleteLayoutNode(raw, "root/node/children/1/tabs/0")).toBeNull();
    expect(deleteLayoutNode({ root: { type: "row", children: [{ tabs: [] }] } }, "root/node/children/0")).toBeNull();
  });
});

describe("hidden docks in the outline", () => {
  it("marks a dock whose hidden member is true and leaves other docks unmarked", () => {
    const outline = layoutOutline({
      root: { tabs: [] },
      docks: { left: { tabs: [], hidden: true }, right: { tabs: [], hidden: "yes" }, bottom: { tabs: [] } },
    });
    const docks = outline.filter((node) => node.kind === "dock");
    expect(docks.map((node) => [node.label, node.hidden])).toEqual([
      ["Dock: left (hidden)", true],
      ["Dock: right", undefined],
      ["Dock: bottom", undefined],
    ]);
  });
});
