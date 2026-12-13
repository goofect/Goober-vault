import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("fallback workspace styles", () => {
  it("hides Dockview close actions while the code fallback is active", () => {
    const styles = readFileSync("src/styles/workspace.css", "utf8");

    expect(styles).toMatch(/\.workspace-shell\[data-fallback\]\s+\.dv-tab\s+\.dv-default-tab-action\s*\{\s*display:\s*none;\s*\}/);
  });
});
