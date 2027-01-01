import { describe, expect, it } from "vitest";
import { normalizeWeights, resolveSplitWeights } from "./splitWeights";

describe("workspace split weights", () => {
  it("normalizes relative weights without changing their order", () => {
    expect(normalizeWeights([3, 1])).toEqual([0.75, 0.25]);
    expect(normalizeWeights([2, 0, 2])).toEqual([0.5, 0, 0.5]);
  });

  it("keeps ratios for finite weights whose sum would overflow", () => {
    const weights = [Number.MAX_VALUE, Number.MAX_VALUE];
    expect(normalizeWeights(weights)).toEqual([0.5, 0.5]);
  });

  it("uses the mean of valid siblings for invalid layout weights", () => {
    expect(resolveSplitWeights([0.2, 0.3, null, null])).toEqual([0.2, 0.3, 0.25, 0.25]);
    for (const weights of [
      resolveSplitWeights([null, null, null]),
      resolveSplitWeights([Number.MAX_VALUE, Number.MAX_VALUE, null]),
    ]) {
      expect(weights[0]).toBeCloseTo(1 / 3, 14);
      expect(weights[1]).toBeCloseTo(1 / 3, 14);
      expect(weights[2]).toBeCloseTo(1 / 3, 14);
    }
    expect(resolveSplitWeights([0.2, 0, -1, Number.NaN])).toEqual([0.25, 0.25, 0.25, 0.25]);
  });

  it("rejects malformed weight vectors", () => {
    for (const weights of [[], [1], [0, 0], [-1, 2], [1, Number.NaN], [1, Number.POSITIVE_INFINITY]]) {
      expect(() => normalizeWeights(weights)).toThrow(RangeError);
    }
  });
});
