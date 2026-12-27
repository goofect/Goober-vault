// What a person's own CSS cannot override, even with !important (REQ-WRK-21).
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const index = readFileSync("src/styles/index.css", "utf8");
const css = ["protected.css", "guards.css", "layers.css"].map((name) => readFileSync(`src/styles/${name}`, "utf8")).join("\n").replace(/\/\*[\s\S]*?\*\//g, "")
  // layers.css also places the layers, which anyone's CSS may change.
  .replace(/@layer shell \{(?:[^{}]*\{[^{}]*\})*\s*\}/g, "");
const rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, selector, body]) => ({
  selector: selector.trim(),
  declarations: body.split(";").map((part) => part.trim()).filter(Boolean),
}));
const propertiesFor = (part) => rules
  .filter(({ selector }) => selector.includes(part))
  .flatMap(({ declarations }) => declarations.map((declaration) => declaration.split(":")[0]));

describe("protected rules", () => {
  it("sit in an earlier layer than the user's and the looks', where !important wins", () => {
    const layers = index.match(/@layer ([^;]+);/)[1].split(",").map((name) => name.trim());
    expect(index).toContain('@import "./protected.css" layer(tokens);');
    // Looks a person chose sit over their CSS, and their CSS over a theme's (REQ-WRK-59).
    expect(layers.slice(-3)).toEqual(["theme-css", "user-override", "looks"]);
    expect(layers.indexOf("tokens")).toBeLessThan(layers.indexOf("shell"));
    // Loaded later than the others, so it names its layer itself.
    expect(readFileSync("src/styles/guards.css", "utf8")).toContain("@layer tokens {");
    expect(rules.length).toBeGreaterThan(5);
    for (const { declarations } of rules) {
      for (const declaration of declarations) expect(declaration).toMatch(/ !important$/);
    }
  });

  it.each([":root", "body", '[data-part="workbench"]', '[data-part="palette"][open]'])("keep %s visible and usable", (part) => {
    expect(propertiesFor(part)).toEqual(expect.arrayContaining(
      ["display", "visibility", "opacity", "pointer-events", "filter", "clip-path", "transform", "translate", "scale", "rotate", "zoom", "mask", "content-visibility"],
    ));
  });

  it("fix the metrics of a note's lines, with a token for every height", () => {
    expect(propertiesFor(".cm-line")).toEqual(expect.arrayContaining(
      ["height", "min-height", "max-height", "margin-block", "padding-block", "line-height"],
    ));
    const tokens = readFileSync("src/styles/tokens.css", "utf8");
    for (const [, token] of css.matchAll(/var\((--editor-[a-z0-9-]+)\)/g)) expect(tokens).toMatch(new RegExp(`${token}: [\\d.]+px;`));
  });
});

describe("guards a person can switch off", () => {
  it.each(["focus", "motion"])("hold the %s guard unless this device turned it off", (guard) => {
    const held = rules.filter(({ selector }) => selector.includes(`[data-guard-${guard}="off"]`));
    expect(held.length).toBeGreaterThan(0);
    for (const { selector } of held) {
      for (const one of selector.split(/,\s*\n/)) expect(one).toContain(`:root`);
    }
  });
});
