import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("application overlay styles", () => {
  it("hides Dockview close actions while the code fallback is active", () => {
    const styles = readFileSync("src/styles/workspace.css", "utf8");

    expect(styles).toMatch(/\.workspace-shell\[data-fallback\]\s+\.dv-tab\s+\.dv-default-tab-action\s*\{\s*display:\s*none;\s*\}/);
  });

  it("uses a fully logical position area in the editor popover rules", () => {
    const styles = readFileSync("src/styles/editor.css", "utf8");

    expect(styles).toContain("(position-area: block-end span-inline-end)");
    expect(styles.match(/position-area:\s*block-end span-inline-end;/g)).toHaveLength(2);
    expect(styles).not.toContain("block-end span-right");
  });

  it("styles board cards with the semantic surface and density tokens", () => {
    const styles = readFileSync("src/styles/workspace.css", "utf8");
    const board = styles.slice(styles.indexOf(".workspace-board-shell"), styles.indexOf(".problems-panel {"));

    expect(board).toContain("var(--surface-elevated)");
    expect(board).toContain("var(--surface-base)");
    expect(board).toContain("var(--border-subtle)");
    expect(board).toContain("var(--space)");
    expect(board).toContain("var(--row-height)");
    expect(board).not.toMatch(/(?:#[\da-f]{3,8}\b|rgba?\(|\b\d+(?:px|rem|em)\b)/i);
  });
});
