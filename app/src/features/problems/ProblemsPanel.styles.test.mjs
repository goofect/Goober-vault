import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("Problems panel styles", () => {
  it("uses semantic tokens for row size, spacing, and severity color", () => {
    const styles = readFileSync("src/styles/workspace.css", "utf8");
    const indexStyles = readFileSync("src/styles/index.css", "utf8");
    const panel = styles.slice(styles.indexOf(".problems-panel {"), styles.indexOf('[data-part="drag-ghost"]'));

    expect(panel).toContain("var(--row-height)");
    expect(panel).toContain("px-3 py-2");
    expect(indexStyles).toContain("--spacing: var(--space)");
    expect(panel).toContain("text-danger");
    expect(panel).not.toMatch(/(?:#[\da-f]{3,8}\b|rgba?\(|\b\d+(?:px|rem|em)\b)/i);
  });
});
