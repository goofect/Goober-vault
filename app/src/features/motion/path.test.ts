import { describe, expect, it } from "vitest";
import { pathOf, starts } from "./path";

describe("the paths that parts stand on", () => {
  it("goes round a circle from the top, and starts again after the end", () => {
    const circle = pathOf("circle", 200, 200);
    expect(circle.length).toBeCloseTo(Math.PI * 200, 0);
    const top = circle.at(0);
    expect([top.x, top.y]).toEqual([expect.closeTo(0), expect.closeTo(-100)]);
    expect(circle.at(circle.length / 4).x).toBeCloseTo(100, 0);
    expect(circle.at(circle.length * 1.25).x).toBeCloseTo(100, 0);
    expect(circle.at(-circle.length / 4).x).toBeCloseTo(-100, 0);
    expect(circle.at(circle.length / 4).turn).toBeCloseTo(90, -1);
  });

  it("goes along at one speed, whatever the shape", () => {
    for (const shape of ["row", "column", "circle", "arch", "wave", "box"] as const) {
      const path = pathOf(shape, 300, 120);
      const steps = Array.from({ length: 50 }, (_, index) => [path.at(index * path.length / 50), path.at((index + 0.5) * path.length / 50)] as const);
      for (const [from, to] of steps) expect(Math.hypot(to.x - from.x, to.y - from.y)).toBeLessThanOrEqual(path.length / 100 + 0.01);
    }
  });

  it("stands words one after another in the middle, and copies evenly", () => {
    expect(starts([10, 20, 10], "wave", 100, 0, false)).toEqual([35, 50, 65]);
    expect(starts([10, 20, 10], "circle", 100, 5, false)).toEqual([-20, 0, 20]);
    expect(starts([10, 10], "circle", 100, 0, true)).toEqual([0, 50]);
    expect(starts([10, 10], "row", 100, 0, true)).toEqual([25, 75]);
    expect(starts([], "row", 100, 0, true)).toEqual([]);
  });
});
