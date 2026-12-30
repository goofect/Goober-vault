import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync("src/styles/editor.css", "utf8");
const extensions = readFileSync("src/features/editor/extensions.ts", "utf8");

// CodeMirror's theme sets a line's own side padding, and it is unlayered, so `padding-left` in a
// layered rule does nothing: lists lost their indent and quotes touched their rule.
describe("line insets", () => {
  it("takes a line's inset from the class on it", () => {
    expect(extensions).toContain('".cm-line": { paddingInline: "var(--line-inset, 0) 0" }');
  });

  it.each(["quote", "callout", "list", "indented", "codeblock"])("insets a %s line", (kind) => {
    const rules = [...css.matchAll(new RegExp(`\\.editor \\.cm-lp-${kind} \\{([^}]*)\\}`, "g"))].map((match) => match[1]).join();
    expect(rules).toContain("--line-inset:");
    expect(rules).not.toContain("padding-left");
  });
});
