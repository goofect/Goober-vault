import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("property rows", () => {
  const styles = readFileSync("src/features/record/record.css", "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const body = (selector) => [...styles.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .find(([, names, rule]) => names.split(",").some((name) => name.trim() === selector) && rule.includes("grid-template-columns"))?.[2] ?? "";

  // Each row is a grid of its own, so a column sized by its words would put every value somewhere else.
  it("starts every value at the same place, and never makes a row wider than the panel", () => {
    const columns = body(".property-inspector-row").match(/grid-template-columns:([^;]*);/)?.[1].trim();
    expect(columns).toBe("clamp(4rem, 30%, 9rem) minmax(0, 1fr)");
    expect(body(".property-inspector")).toContain("grid-template-columns: minmax(0, 1fr);");
  });

  it("lays Define over the row, so it takes no room from the value", () => {
    expect(styles.match(/\.property-inspector-define\s*\{([^}]*)\}/)?.[1]).toContain("@apply absolute");
  });
});
