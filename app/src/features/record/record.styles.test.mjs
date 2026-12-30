import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// WCAG 1.4.11: the edge of a field, menu or bordered button needs 3:1. --border-control has it
// (tokens.test.mjs); --line is for separators and containers only.
const CONTROLS = [
  '.property-inspector-control:not([type="checkbox"]):is(:hover, :focus-visible)',
  ".property-inspector-add-form button",
  ".property-inspector-transition-action",
  ".property-inspector-define",
];

describe("property control edges", () => {
  const styles = readFileSync("src/features/record/record.css", "utf8");
  const rules = [...styles.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)];

  it.each(CONTROLS)("draws the edge of %s with --border-control", (control) => {
    const bordered = rules.filter(([, selector, body]) => selector.trim().endsWith(control) && /\bborder\b|border-color|border-line/.test(body));
    expect(bordered.length).toBeGreaterThan(0);
    for (const [, , body] of bordered) {
      expect(body).not.toMatch(/border-line|var\(--line\)/);
      expect(body).toContain("var(--border-control)");
    }
  });
});

describe("the strip along the bottom of a note", () => {
  const styles = readFileSync("src/features/record/record.css", "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const strip = '.note-properties[data-place="strip"]';
  const body = (selector) => [...styles.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .find(([, names]) => names.split(",\n").some((name) => name.trim() === selector))?.[2] ?? "";

  it("leaves the text most of the note, and scrolls what does not fit", () => {
    expect(Number(body(strip).match(/max-height: (\d+)%/)?.[1])).toBeLessThan(50);
    // A line may get lower than what is in it, and each part of the inspector is a line of its own.
    expect(body(strip)).toContain("grid-auto-rows: minmax(0, auto)");
    expect(body(`${strip} > .property-inspector`)).toContain("display: contents");
    for (const parts of [`${strip} > :not(.property-inspector, .note-properties-tools)`, `${strip} > .property-inspector > *`]) {
      expect(body(parts)).toMatch(/max-height: 100%; overflow: auto/);
    }
    // Scrolling the strip itself would cut off the list of choices that opens above it.
    expect(body(strip)).not.toContain("overflow");
  });
});
