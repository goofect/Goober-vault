import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

// Note HTML keeps its classes, so anything that positions against the window must sit on a
// class the sanitiser drops.
const rust = readFileSync("../crates/core/src/markdown.rs", "utf8");
const list = rust.match(/RESERVED_CLASS_PREFIXES: &\[&str\] = &\[([^\]]*)\]/)[1];
const reserved = [...list.matchAll(/"([^"]+)"/g)].map((match) => match[1]);

describe("fixed-position app styles", () => {
  it("only match classes that note HTML cannot use", () => {
    const open = [];
    for (const file of readdirSync("src", { recursive: true }).filter((name) => name.endsWith(".css"))) {
      const css = readFileSync(join("src", file), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
      for (const [, selectors, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
        if (!/position:\s*fixed|@apply[^;]*\bfixed\b/.test(body)) continue;
        for (const selector of selectors.split(",")) {
          const classes = [...selector.matchAll(/\.([a-zA-Z][\w-]*)/g)].map((match) => match[1]);
          if (!classes.some((name) => reserved.some((prefix) => name.startsWith(prefix)))) open.push(`${file}: ${selector.trim()}`);
        }
      }
    }
    expect(reserved).toContain("cm-");
    expect(open).toEqual([]);
  });
});
