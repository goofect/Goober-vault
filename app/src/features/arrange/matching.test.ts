import { expect, it } from "vitest";
import { PIECES } from "./contents";
import { closest } from "./matching";

it("finds the pieces closest in shape to a box", () => {
  const first = (w: number, h: number, count = 3) => closest(w, h, PIECES, count).map(({ label }) => label);
  expect(first(120, 120, 1)).toEqual(["Shape"]);
  expect(first(320, 18, 1)).toEqual(["Separator"]);
  expect(first(150, 44)).toContain("Button");
  expect(first(240, 66)).toContain("TextField");
  expect(first(260, 520, 1)).toEqual(["FileTree"]);
  expect(first(700, 620, 1)).toEqual(["NoteEditor"]);
  expect(first(1, 0, 6)).toHaveLength(6);
});
