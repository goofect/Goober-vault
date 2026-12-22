import { describe, expect, it } from "vitest";
import { docksToFold } from "./dockRoom";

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

  it("leaves a dock alone that is folded already", () => {
    expect(docksToFold(560, [{ ...right, folded: true }, left], 36)).toEqual(["left"]);
  });
});
