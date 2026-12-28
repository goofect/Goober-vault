import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("definition dialog styles", () => {
  it("wraps a long name in a list instead of scrolling the dialog sideways", () => {
    const styles = readFileSync("src/features/definitions/definitions.css", "utf8");
    expect(styles).toMatch(/\.definition-list li \{[^}]*overflow-wrap: anywhere/);
  });
});
