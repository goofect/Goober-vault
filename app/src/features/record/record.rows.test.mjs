import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// The direct rows have three columns (key, value, source). "Define" is a fourth item on a link row,
// so it needs a column of its own, or it wraps onto a second line.
describe("property rows", () => {
  const styles = readFileSync("src/features/record/record.css", "utf8");

  it("keeps the Define button on the row's first line", () => {
    const rule = styles.match(/\.property-inspector-list \.property-inspector-define\s*\{([^}]*)\}/)?.[1] ?? "";
    expect(rule).toContain("grid-row: 1;");
    expect(rule).toContain("grid-column: 4;");
  });
});
