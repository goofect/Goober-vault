import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// Note HTML keeps inline `transform` and `margin`, so what holds it must clip it (REQ-EDT-21).
const CONTAINERS = ["cm-lp-embed-static", "cm-lp-html-block"];
const css = readFileSync("src/styles/components.css", "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

describe("note HTML containers", () => {
  it.each(CONTAINERS)("clip what .%s holds", (name) => {
    const rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)];
    const clipping = rules.filter(([, , body]) => /contain:\s*paint\s*;/.test(body));
    const selectors = clipping.flatMap(([, list]) => list.split(",").map((selector) => selector.trim()));
    expect(selectors).toContain(`.${name}`);
  });
});
