import { describe, expect, it } from "vitest";
import { contrast, fromHsv, parseColor, textOn, toHex, toHsv } from "./color";

describe("colors", () => {
  it("reads codes and computed colors, and nothing else", () => {
    expect(parseColor("#fa0")).toEqual({ r: 255, g: 170, b: 0 });
    expect(parseColor("FFAA00")).toEqual({ r: 255, g: 170, b: 0 });
    expect(parseColor("rgb(1, 2, 3)")).toEqual({ r: 1, g: 2, b: 3 });
    expect(parseColor("rgb(1 2 3 / 100%)")).toEqual({ r: 1, g: 2, b: 3 });
    for (const other of ["", "#12345", "red", "rgba(0, 0, 0, 0)", "rgb(1 2 3 / 50%)"]) expect(parseColor(other)).toBeNull();
  });

  it("goes to hue and back without changing the color", () => {
    for (const code of ["#000000", "#ffffff", "#808080", "#ff0000", "#00ff00", "#0000ff", "#12ab9f", "#f4a261", "#7f0f7e"]) {
      expect(toHex(fromHsv(toHsv(parseColor(code)!)))).toBe(code);
    }
  });

  it("measures contrast and picks the text that reads better", () => {
    expect(contrast(parseColor("#000")!, parseColor("#fff")!)).toBeCloseTo(21);
    expect(textOn(parseColor("#102040")!)).toBe("#f5f5f5");
    expect(textOn(parseColor("#ffe9a8")!)).toBe("#1a1a1a");
  });
});
