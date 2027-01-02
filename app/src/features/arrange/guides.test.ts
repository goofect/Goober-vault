import { describe, expect, it } from "vitest";
import { lineUps, shareNear } from "./guides";

const rect = (left: number, top: number, width = 100, height = 40) => ({ left, top, width, height });
const WINDOW = { w: 1200, h: 800 };

describe("guides", () => {
  it("name the share of a space that a line is close to", () => {
    expect(shareNear(603, 0, 1200)).toEqual({ at: 600, label: "Half" });
    expect(shareNear(504, 100, 1200)).toEqual({ at: 500, label: "A third" });
    expect(shareNear(560, 0, 1200)).toBeNull();
  });

  it("show what a piece nearly lines up with, and how far it is", () => {
    const near = lineUps(rect(203, 300), [rect(200, 100)], WINDOW);
    expect(near).toMatchObject({ dx: -3, dy: 0 });
    expect(near.guides).toEqual([{ dir: "row", at: 200, from: 100, to: 340, label: undefined }]);
    expect(lineUps(rect(548, 300), [], WINDOW)).toMatchObject({ dx: 2, guides: [{ at: 600, label: "Middle" }] });
    expect(lineUps(rect(130, 300), [rect(200, 100)], WINDOW).guides).toEqual([]);
  });

  it("show equal gaps between the two beside it", () => {
    const near = lineUps(rect(204, 103), [rect(20, 90, 100, 90), rect(380, 80, 90, 90)], WINDOW);
    expect(near.guides[0]).toMatchObject({ dir: "row", at: 250, label: "Equal gaps" });
  });
});
