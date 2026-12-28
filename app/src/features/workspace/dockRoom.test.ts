import { describe, expect, it } from "vitest";
import type { LayoutNode } from "../../host/bindings/LayoutNode";
import { docksToFold, middleNeeded } from "./dockRoom";

const right = { id: "right", width: 240, folded: false };
const left = { id: "left", width: 280, folded: false };

describe("docksToFold", () => {
  it("folds nothing while the middle is readable, and nothing before the window has a size", () => {
    expect(docksToFold(1200, [right, left], 36)).toEqual([]);
    expect(docksToFold(0, [right, left], 36)).toEqual([]);
  });

  it("folds one dock when that is enough, and both when it is not", () => {
    expect(docksToFold(800, [right, left], 36)).toEqual(["right"]);
    expect(docksToFold(560, [right, left], 36)).toEqual(["right", "left"]);
  });

  it("asks for more room the more spaces stand side by side", () => {
    const space: LayoutNode = { node_type: "tabs", id: "space", panels: [] };
    const split = (direction: "row" | "column", ...nodes: LayoutNode[]): LayoutNode =>
      ({ node_type: "split", id: direction, direction, children: nodes.map((node) => ({ weight: 1, node })) });
    expect(middleNeeded(null)).toBe(360);
    expect(middleNeeded(split("column", space, space))).toBe(360);
    // A row adds up its columns; a column takes the widest of its rows.
    const three = split("row", space, split("column", space, split("row", space, space)));
    expect(middleNeeded(three)).toBe(690);
    expect(docksToFold(1176, [{ ...right, width: 258 }, { ...left, width: 212 }], 36, middleNeeded(three))).toEqual([]);
    expect(docksToFold(1050, [right, left], 36, middleNeeded(three))).toEqual(["right"]);
  });

  it("leaves a dock alone that is folded already", () => {
    expect(docksToFold(560, [{ ...right, folded: true }, left], 36)).toEqual(["left"]);
  });
});
