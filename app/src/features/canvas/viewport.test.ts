import { describe, expect, it } from "vitest";
import type { CanvasNode, GraphCanvas } from "../../host";
import {
  CANVAS_ZOOM_MAX,
  CANVAS_ZOOM_MIN,
  clampCanvasZoom,
  effectiveCanvasNodes,
  fitCanvasZoom,
  moveCanvasNode,
  nextCanvasZoom,
  visibleCanvasNodes,
  zoomedScroll,
} from "./viewport";
import { edgeArrows, joinParallelLabels, visibleDrawnEdges } from "./viewport";

const card = (id: string, fields: Partial<CanvasNode> = {}): CanvasNode => ({
  id,
  type: "file",
  x: 0,
  y: 0,
  width: 100,
  height: 80,
  file: "Alpha.md",
  ...fields,
});

describe("canvas zoom", () => {
  it("steps through the zoom levels and stops at the limits", () => {
    expect(nextCanvasZoom(1, 1)).toBe(1.1);
    expect(nextCanvasZoom(1, -1)).toBe(0.9);
    expect(nextCanvasZoom(1.18, -1)).toBe(1.1);
    expect(nextCanvasZoom(CANVAS_ZOOM_MAX, 1)).toBe(CANVAS_ZOOM_MAX);
    expect(nextCanvasZoom(CANVAS_ZOOM_MIN, -1)).toBe(CANVAS_ZOOM_MIN);
    expect(clampCanvasZoom(10)).toBe(CANVAS_ZOOM_MAX);
    expect(clampCanvasZoom(Number.NaN)).toBe(1);
  });

  it("keeps the world point under the pointer in place", () => {
    // The pointer is 100 px into the viewport, scrolled 300 px: world point 400 at zoom 1.
    const scroll = zoomedScroll(300, 100, 1, 2);
    expect((scroll + 100) / 2).toBe(400);
    expect(zoomedScroll(0, 0, 1, 0.5)).toBe(0);
  });

  it("fits every card at the largest step no larger than 100%", () => {
    expect(fitCanvasZoom({ left: 0, top: 0, width: 4000, height: 1000 }, 1000, 800)).toBe(0.25);
    expect(fitCanvasZoom({ left: 0, top: 0, width: 1500, height: 300 }, 1000, 800)).toBe(0.5);
    expect(fitCanvasZoom({ left: 0, top: 0, width: 100, height: 100 }, 1000, 800)).toBe(1);
  });

  it("culls 2,000 cards by the world-unit viewport at any zoom", () => {
    const nodes = Array.from({ length: 2_000 }, (_, index) => card(`n${index}`, { x: index * 200 }));
    const bounds = { left: 0, top: 0, width: 400_000, height: 80 };
    // At 50% a 1,000 px wide viewport shows 2,000 world units: ten cards.
    expect(visibleCanvasNodes(nodes, { left: 0, top: 0, width: 2_000, height: 1_600 }, bounds)).toHaveLength(10);
  });
});

describe("moving canvas cards", () => {
  it("moves a unique canonical card through positions and keeps its stored size", () => {
    const canvas: GraphCanvas = {
      nodes: [card("note", { canonical_id: "note-alpha" })],
      edges: [],
      positions: { "note-alpha": { x: 5, y: 5, width: 300, height: 200 } },
    };
    const moved = moveCanvasNode(canvas, "note", 40, -8);
    expect(moved.positions?.["note-alpha"]).toEqual({ x: 40, y: -8, width: 300, height: 200 });
    expect(moved.nodes?.[0]).toBe(canvas.nodes?.[0]);
    expect(effectiveCanvasNodes(moved.nodes ?? [], moved.positions)[0]).toMatchObject({ x: 40, y: -8 });
  });

  it("moves a text card or a card that shares its canonical ID on the card itself", () => {
    const canvas: GraphCanvas = {
      nodes: [
        card("text", { type: "text", text: "Item", file: undefined }),
        card("twin-a", { canonical_id: "note-bravo" }),
        card("twin-b", { canonical_id: "note-bravo" }),
      ],
      edges: [],
      positions: {},
    };
    const moved = moveCanvasNode(moveCanvasNode(canvas, "text", 10, 20), "twin-b", 30, 40);
    expect(moved.nodes?.[0]).toMatchObject({ x: 10, y: 20 });
    expect(moved.nodes?.[2]).toMatchObject({ x: 30, y: 40 });
    expect(moved.positions).toEqual({});
    expect(moveCanvasNode(canvas, "missing", 1, 1)).toBe(canvas);
  });
});

describe("an arrow drawn in the canvas", () => {
  const card = (id: string, x: number) => ({ id, type: "text" as const, text: id, x, y: 0, width: 100, height: 100 });

  it("joins two cards by their IDs, with the arrowheads it asks for", () => {
    const [edge, ...rest] = visibleDrawnEdges(
      [
        { id: "line", fromNode: "alpha", toNode: "item", label: "owner", fromEnd: "arrow", toEnd: "none" },
        { id: "lost", fromNode: "alpha", toNode: "gone" },
      ],
      [card("alpha", 0), card("item", 300)],
      { left: 0, top: 0, width: 800, height: 600 },
      { left: 0, top: 0, width: 400, height: 100 },
    );
    expect(rest).toEqual([]);
    expect([edge!.x1, edge!.y1, edge!.x2, edge!.y2]).toEqual([100, 50, 300, 50]);
    expect(edge!.edge.predicate).toBe("owner");
    expect(edgeArrows(edge!)).toEqual({ start: true, end: false });
  });
});

describe("lines between the same two cards", () => {
  it("writes one joined label for both directions of a pair", () => {
    const edge = (from: string, to: string, predicate: string) => ({
      edge: { source: from, target: to, predicate, origins: [] },
      source: card(from), target: card(to), x1: 0, y1: 0, x2: 1, y2: 1, labelX: 0, labelY: 0,
    });
    const joined = joinParallelLabels([edge("a", "b", "parent"), edge("a", "c", "blocks"), edge("b", "a", "related"), edge("a", "b", "related")]);
    expect(joined.map((line) => line.label)).toEqual(["", "blocks", "", "parent, related"]);
  });
});
