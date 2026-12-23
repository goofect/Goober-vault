import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("sidebar view tabs styles", () => {
  it("marks the chosen tab by more than its colour (WCAG 1.4.1)", () => {
    const styles = readFileSync("src/styles/components.css", "utf8");
    const selected = styles.match(/\.sidebar-view\[aria-selected="true"\]\s*\{([^}]*)\}/)?.[1] ?? "";

    // A rule under the chosen name, which the others leave empty.
    expect(selected).toContain("border-bottom-color: var(--ornament);");
    expect(styles.match(/\.sidebar-view\s*\{([^}]*)\}/)?.[1]).toContain("border-bottom: 2px solid transparent;");
  });
});
