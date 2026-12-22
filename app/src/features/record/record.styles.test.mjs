import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// WCAG 1.4.11: the edge of a field, menu or bordered button needs 3:1. --border-control has it
// (tokens.test.mjs); --line is for separators and containers only.
const CONTROLS = [
  ".property-inspector-fill",
  ".property-inspector-control:is(:hover, :focus-visible)",
  ".property-inspector-add-form button",
  ".property-inspector-remove-item",
  ".property-inspector-add-item",
  ".property-inspector-transfer",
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
