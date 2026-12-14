import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync("src/styles/editor.css", "utf8");

// CodeMirror measures a block widget's border box only. A vertical margin on one shifts
// every position below it, so clicks land on the wrong line.
describe("editor block widgets", () => {
  for (const block of ["cm-lp-properties", "cm-lp-embed", "cm-lp-view-block"]) {
    it(`gives .${block} no vertical margin`, () => {
      const rule = css.match(new RegExp(`\\.editor \\.${block} \\{([^}]*)\\}`))?.[1];
      expect(rule, block).toBeDefined();
      expect(rule).not.toMatch(/(^|\s)(m|my|mt|mb)-[0-9]|margin(-top|-bottom)?\s*:/);
    });
  }
});
