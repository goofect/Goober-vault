import { readdirSync, readFileSync } from "node:fs";
import { expect, it } from "vitest";

/** Rules outside a layer, or in one that is not declared, would beat the vault's own CSS. */
it("keeps every feature's styles in a declared layer", () => {
  const declared = readFileSync("src/styles/index.css", "utf8").match(/^@layer ([^;{]+);/m)[1].split(/, */);
  const loose = [];
  for (const name of readdirSync("src/features", { recursive: true }).filter((file) => file.endsWith(".css"))) {
    const styles = readFileSync(`src/features/${name}`, "utf8").replace(/\/\*[^]*?\*\//g, "").replace(/^@(?:import|reference)[^;]*;/gm, "");
    for (const [, opening] of styles.matchAll(/^([^\s}][^{}]*)\{/gm)) {
      if (opening.startsWith("@keyframes")) continue;
      const layer = /^@layer (\S+) $/.exec(opening)?.[1];
      if (!declared.includes(layer)) loose.push(`${name}: ${opening.trim()}`);
    }
  }
  expect(loose).toEqual([]);
});
