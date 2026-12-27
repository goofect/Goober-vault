import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// Layout is not run here. A panel beside the workspace names the grid's areas with the status bar
// at the bottom, so each such rule needs a twin for a bar at the top, or the panel loses its place.
const TOP = ':has(> [data-part="statusbar"][data-place="top"])';

describe.each(["src/features/looks/looks.css", "src/features/library/library.css"])("%s", (file) => {
  const rules = [...readFileSync(file, "utf8").matchAll(/(\[data-part="workbench"\]\[[^{]*?)\s*\{[^}]*grid-template-areas:\s*([^;}]+)/g)]
    .map(([, selector, areas]) => ({ selector: selector.trim(), rows: areas.match(/"[^"]*"/g) }));

  it("keeps every panel's place with the status bar at the top", () => {
    const bottom = rules.filter(({ selector }) => !selector.includes(TOP));
    expect(bottom.length).toBeGreaterThan(0);
    for (const { selector, rows } of bottom) {
      const twin = rules.find((rule) => rule.selector === `${selector}${TOP}`);
      expect(twin?.rows, selector).toEqual([...rows].reverse());
    }
  });
});
