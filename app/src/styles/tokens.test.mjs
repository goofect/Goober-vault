import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (name) => readFileSync(new URL(name, import.meta.url), "utf8");

describe("theme token contract", () => {
  it("declares the app layer order before the Tailwind reference and layered files", () => {
    const index = read("./index.css");
    const order = "@layer reset, tokens, shell, editor, plugin, user-override;";
    expect(index.indexOf(order)).toBeGreaterThanOrEqual(0);
    expect(index.indexOf(order)).toBeLessThan(index.indexOf('@reference "tailwindcss";'));
    expect(index).toContain('@import "./tokens.css" layer(tokens);');
    expect(index).toContain('@import "./tokens-dark.css" layer(tokens);');
    expect(index).toContain('@import "./components.css" layer(shell);');
    expect(index).toContain('@import "./editor.css" layer(editor);');
    expect(index).not.toContain('@import "tailwindcss"');
  });

  it("keeps semantic, dark-theme, and density values on the root", () => {
    const tokens = read("./tokens.css");
    const dark = read("./tokens-dark.css");
    const root = tokens.match(/:root\s*\{([^}]*)\}/s)?.[1] ?? "";
    for (const name of [
      "surface-base",
      "surface-elevated",
      "surface-overlay",
      "border-subtle",
      "text-primary",
      "text-secondary",
      "accent",
      "accent-contrast",
      "focus-ring",
      "density-scale",
    ]) {
      expect(root).toContain(`--${name}:`);
    }
    expect(dark).toContain(":root:not([data-theme=\"light\"])");
    expect(dark).toContain(':root[data-theme="dark"]');
    expect(tokens).toMatch(/:root\[data-density="compact"\]\s*\{[^}]*--density-scale:\s*0\.875/s);
  });
});
