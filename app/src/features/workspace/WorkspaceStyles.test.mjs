import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("application overlay styles", () => {
  it("hides Dockview close actions while the code fallback is active", () => {
    const styles = readFileSync("src/styles/workspace.css", "utf8");

    expect(styles).toMatch(/\[data-part="shell"\]\[data-fallback\]\s+\.dv-tab\s+\.dv-default-tab-action\s*\{\s*display:\s*none;\s*\}/);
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

  // Layout is not run here, so these check the declarations the layout depends on.
  const rule = (selector) => {
    const styles = readFileSync("src/styles/workspace.css", "utf8");
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return styles.match(new RegExp(`(?:^|\\n)\\s*${escaped}\\s*\\{([^}]*)\\}`))?.[1] ?? "";
  };

  it("sizes table columns from the panel, so every row lines up", () => {
    for (const selector of [".query-table-header", ".query-table-row"]) {
      expect(rule(selector), selector).toMatch(/\bw-full\b/);
      expect(rule(selector), selector).toMatch(/min-width:\s*min-content;/);
      expect(rule(selector), selector).not.toContain("w-max");
    }
  });

  it("keeps the board no taller than its panel, so columns scroll on their own", () => {
    expect(rule(".workspace-board-scroll")).toMatch(/\bflex\b.*\bflex-col\b/);
    // An explicit minimum lets the columns shrink to the panel, down to a heading and a card.
    expect(rule(".workspace-board-columns")).toContain("min-block-size: calc(6 * var(--row-height))");
    expect(rule(".workspace-board-columns")).not.toContain("min-h-full");
  });

  it.each([".workspace-board-entry", ".workspace-board-path"])("never squeezes %s on a full card", (selector) => {
    expect(rule(selector)).toMatch(/\bshrink-0\b/);
  });

  it("keeps an embedded view from widening the note around it", () => {
    expect(rule(".editor .cm-lp-view-block")).toMatch(/contain:\s*inline-size;/);
    // A read-only table cannot shrink to that width, so it scrolls.
    expect(rule(".view-block-static-scroll")).toMatch(/overflow-x:\s*auto;/);
  });

  it("counts a list row's padding inside its height and width", () => {
    expect(rule(".query-list-option")).toMatch(/\bbox-border\b/);
  });

  it("keeps room for the list of problems in a short panel", () => {
    expect(rule(".problems-panel")).toMatch(/\boverflow-y-auto\b/);
    expect(rule(".problems-panel-scroll")).toMatch(/min-height:\s*calc\(3 \* var\(--row-height\)\);/);
    expect(rule(".problems-panel-part")).toMatch(/\bshrink-0\b/);
    // Its padding counts inside its width, or the list scrolls sideways.
    expect(rule(".problems-panel-item")).toMatch(/\bbox-border\b/);
  });

  it("puts the list of hidden tabs above the panel", () => {
    expect(rule(".workspace-theme")).toMatch(/--dv-overlay-z-index:\s*var\(--layer-popover\);/);
  });

  it("scrolls the layout file dialog's body in a narrow window, so Save and Cancel stay in reach", () => {
    const styles = readFileSync("src/features/workspace/layoutEditor.css", "utf8");
    const narrow = styles.slice(styles.indexOf("@media (max-width: 42rem)"));
    expect(narrow.match(/\.layout-editor-body\s*\{([^}]*)\}/)?.[1]).toMatch(/grid-auto-rows:\s*max-content;.*overflow:\s*auto;/);
  });
});
