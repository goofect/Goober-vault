import { describe, expect, it } from "vitest";
import { cut, place, space, type Split } from "./arrangeTree";
import { draw, snapped } from "./drawing";
import { readStroke, type Point } from "./stroke";

const W = 1200;
const H = 800;
const along = (...corners: Point[]): Point[] => corners.flatMap((to, index) => {
  const from = corners[index - 1];
  return from ? Array.from({ length: 12 }, (_, step): Point => [
    from[0] + (to[0] - from[0]) * (step + 1) / 12, from[1] + (to[1] - from[1]) * (step + 1) / 12,
  ]) : [to];
});
const stroke = (tree: ReturnType<typeof space> | Split, points: Point[], snap = false) => {
  const placed = place(tree, W, H);
  const started = placed.spaces.find(({ x, y, w, h }) => points[0][0] >= x && points[0][0] < x + w && points[0][1] >= y && points[0][1] < y + h)!;
  return draw(tree, placed, started, points, snap);
};
const boxes = (tree: NonNullable<ReturnType<typeof draw>["next"]>) => place(tree, W, H).spaces.map(({ x, y, w, h }) => [x, y, w, h]);

describe("reading a stroke", () => {
  it("tells lines, boxes, corners and scribbles apart", () => {
    expect(readStroke(along([400, 50], [410, 700]))).toMatchObject({ kind: "line", dir: "row" });
    expect(readStroke(along([50, 400], [900, 380]))).toMatchObject({ kind: "line", dir: "column" });
    expect(readStroke(along([200, 200], [600, 200], [600, 500], [200, 500], [205, 210]))).toMatchObject({ kind: "box", l: 200, r: 600 });
    const corner = readStroke(along([700, 795], [700, 400], [1190, 400]));
    expect(corner).toMatchObject({ kind: "box", l: 700, t: 400 });
    expect(corner.r).toBeGreaterThan(W);
    expect(corner.b).toBeGreaterThan(H);
    expect(readStroke(along([550, 300], [650, 320], [550, 340], [650, 360], [550, 380]))).toMatchObject({ kind: "scribble" });
  });
});

describe("drawing", () => {
  it("divides exactly where the hand let go, with nothing snapping", () => {
    expect(boxes(stroke(space(), along([407, 50], [407, 700])).next!)).toEqual([[0, 0, 407, 800], [407, 0, 793, 800]]);
  });

  it("goes to a third when Shift is held", () => {
    expect(boxes(stroke(space(), along([407, 50], [407, 700]), true).next!)[0]).toEqual([0, 0, 400, 800]);
    expect(snapped(440, 0, W, "row", [])).toBe(440);
  });

  it("divides every space a long line runs through", () => {
    const start = space();
    const two = cut(start, start.id, "column", 400, H);
    expect(boxes(stroke(two as Split, along([500, 20], [500, 780])).next!)).toHaveLength(4);
    expect(boxes(stroke(two as Split, along([500, 20], [500, 380])).next!)).toHaveLength(3);
  });

  it("cuts a box and a corner", () => {
    const box = stroke(space(), along([200, 200], [600, 200], [600, 500], [200, 500], [205, 210]));
    expect(box.box).toMatchObject({ x: 200, y: 200, w: 400, h: 300 });
    expect(stroke(space(), along([700, 795], [700, 400], [1190, 400])).box).toMatchObject({ x: 700, y: 400, w: 500, h: 400 });
  });

  it("takes a small ring for a piece that lies over the window, also a low one", () => {
    const ring = (w: number, h: number) => stroke(space(), along([200, 200], [200 + w, 200], [200 + w, 200 + h], [200, 200 + h], [202, 206]));
    expect(ring(140, 32)).toMatchObject({ next: null, over: { x: 200, y: 200, w: 140, h: 32 } });
    expect(ring(300, 180).over).toMatchObject({ w: 300, h: 180 });
    // One that is large enough is a space.
    expect(ring(500, 300).box).toMatchObject({ w: 500, h: 300 });
    // A line that wavers is still a line.
    expect(stroke(space(), along([200, 200], [600, 208], [900, 196])).next).not.toBeNull();
  });

  it("rubs out a line that is scribbled over", () => {
    const start = space();
    const two = cut(start, start.id, "row", 600, W) as Split;
    const drawn = stroke(two, along([550, 300], [650, 320], [550, 340], [650, 360], [550, 380]));
    expect(drawn.rub?.line).toBe(two.id);
    expect(boxes(drawn.next!)).toEqual([[0, 0, W, H]]);
    expect(stroke(two, along([150, 300], [250, 320], [150, 340], [250, 360], [150, 380])).next).toBeNull();
  });

  it("divides nothing that would become too small", () => {
    const start = space();
    const narrow = cut(start, start.id, "row", 70, W) as Split;
    expect(stroke(narrow, along([35, 50], [35, 700])).next).toBeNull();
  });
});
