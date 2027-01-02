import { describe, expect, it } from "vitest";
import type { LayoutMotionChange } from "../../host";
import { lookOf, markOf, wordsOf, type Running } from "./drawn";
import { partsOf, split } from "./split";

const at = (share: number, ...changes: LayoutMotionChange[]): Running =>
  changes.map((change) => ({ step: { on: "show" as const, change }, runner: { leaves: 0, tick: () => false, share: () => share } }));

describe("how a moving part looks", () => {
  it("adds what the steps change, and says nothing of a part at rest", () => {
    expect(lookOf(at(0, { y: 20, opacity: 0, size: 2, blur: 4 }), 0, 400)).toEqual({});
    expect(lookOf(at(0.5, { y: 20, opacity: 0 }, { y: 10, size: 2 }), 0, 400)).toEqual({
      transform: "translate(calc(0px + 0%), calc(15px + 0%)) scale(1.5)", opacity: "0.5",
    });
    expect(lookOf(at(0.5, { weight: 800, color: "#336699" }), 0, 400)).toEqual({ "font-weight": "600", color: "color-mix(in oklab, #336699 50%, currentColor)" });
  });

  it("stays within what can be drawn when a spring goes past its end", () => {
    expect(lookOf(at(1.4, { opacity: 0, size: 0 }), 0, 400)).toEqual({ transform: "scale(0)", opacity: "0" });
    expect(markOf(at(-0.3, { mark: 1 }), true)).toBe(0);
  });

  it("counts to a number as it is written, and mixes up letters but not signs", () => {
    expect(wordsOf(at(1, { count: 0 }), 0, "$12,480.50 left", 0)).toBe("$0.00 left");
    expect(wordsOf(at(0, { count: 0 }), 0, "$12,480.50 left", 0)).toBe("$12,480.50 left");
    expect(wordsOf(at(0.5, { count: 0 }), 0, "1000", 0)).toBe("500");
    const mixed = wordsOf(at(1, { scramble: 1 }), 0, "Alpha, 12!", 3);
    expect(mixed).toMatch(/^[A-Z][a-z]{4}, \d\d!$/);
    expect(wordsOf(at(0.5, { scramble: 1 }), 0, "Alpha", 3).startsWith("Al")).toBe(true);
    expect(wordsOf(at(0, { scramble: 1 }), 0, "Alpha", 3)).toBe("Alpha");
  });

  it("splits a text without losing any of it", () => {
    const text = "Alpha  goes\nhere";
    for (const by of ["whole", "lines", "words", "letters"] as const) {
      expect(split(text, by).map((run) => "parts" in run ? run.parts.join("") : run.space).join("")).toBe(text);
    }
    expect(partsOf(split("e\u0301a", "letters"))).toEqual(["e\u0301", "a"]);
    // Letters that join would fall apart, so these move by the word.
    expect(partsOf(split("سلام ab", "letters"))).toEqual(["سلام", "a", "b"]);
    expect(split("")).toEqual([]);
  });
});
