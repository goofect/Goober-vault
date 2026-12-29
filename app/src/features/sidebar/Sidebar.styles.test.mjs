import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("sidebar view tabs styles", () => {
  it("marks the chosen tab by more than its colour (WCAG 1.4.1)", () => {
    const styles = readFileSync("src/styles/components.css", "utf8");
    const selected = styles.match(/\.sidebar-view\[aria-selected="true"\]\s*\{([^}]*)\}/)?.[1] ?? "";

    // A filled pill and a heavier weight: the weight is what does not rest on colour.
    expect(selected).toContain("bg-selection");
    expect(selected).toContain("font-semibold");
  });
});
