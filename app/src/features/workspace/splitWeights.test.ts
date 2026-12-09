import { describe, expect, it } from "vitest";
import { normalizeWeights, splitSizes } from "./splitWeights";

describe("workspace split weights", () => {
  it("normalizes relative weights without changing their order", () => {
    expect(normalizeWeights([3, 1])).toEqual([0.75, 0.25]);
    expect(normalizeWeights([2, 0, 2])).toEqual([0.5, 0, 0.5]);
  });

  it("scales weights to the available size and assigns the remainder to the last child", () => {
    const sizes = splitSizes([3, 1], 100);
    expect(sizes[0]).toBeCloseTo(75);
    expect(sizes[1]).toBeCloseTo(25);
    expect(sizes.reduce((sum, size) => sum + size, 0)).toBe(100);

    const thirds = splitSizes([1, 1, 1], 100);
    expect(thirds.every((size) => Math.abs(size - 100 / 3) < Number.EPSILON * 100)).toBe(true);
    expect(thirds.reduce((sum, size) => sum + size, 0)).toBe(100);
  });

  it("keeps zero weights at zero and supports a zero-sized container", () => {
    expect(splitSizes([0, 1], 1200)).toEqual([0, 1200]);
    expect(splitSizes([1, 2, 1], 0)).toEqual([0, 0, 0]);
  });

  it("rejects malformed weight vectors and sizes", () => {
    for (const weights of [[], [1], [0, 0], [-1, 2], [1, Number.NaN], [1, Number.POSITIVE_INFINITY]]) {
      expect(() => normalizeWeights(weights)).toThrow(RangeError);
      expect(() => splitSizes(weights, 100)).toThrow(RangeError);
    }
    expect(() => splitSizes([1, 1], -1)).toThrow(RangeError);
    expect(() => splitSizes([1, 1], Number.POSITIVE_INFINITY)).toThrow(RangeError);
  });
});
