// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (name) => readFileSync(new URL(name, import.meta.url), "utf8");

describe("theme token contract", () => {
  it("resolves every root token in explicit light and dark themes", () => {
    const tokens = read("./tokens.css");
    const dark = read("./tokens-dark.css");
    const style = document.createElement("style");
    style.textContent = `${tokens}\n${dark}`;
    document.head.append(style);
    const root = document.documentElement;
    const rootBlock = tokens.match(/:root\s*\{([^}]*)\}/s)?.[1] ?? "";
    const names = [...rootBlock.matchAll(/--([\w-]+)\s*:/g)].map((match) => match[1]);
    try {
      const resolved = {};
      for (const theme of ["light", "dark"]) {
        root.dataset.theme = theme;
        const computed = getComputedStyle(root);
        resolved[theme] = Object.fromEntries(names.map((name) => [name, computed.getPropertyValue(`--${name}`).trim()]));
        for (const name of names) expect(resolved[theme][name], `${name} in ${theme}`).not.toBe("");
      }
      expect(resolved.dark["surface-base"]).not.toBe(resolved.light["surface-base"]);
      expect(resolved.dark["text-primary"]).not.toBe(resolved.light["text-primary"]);
    } finally {
      style.remove();
      delete root.dataset.theme;
      delete root.dataset.density;
    }
  });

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

    const components = read("./components.css");
    expect(components).toContain(".command-palette::backdrop { background: var(--backdrop-scrim); }");
    expect(components).not.toContain("color-scheme: light dark");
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
      "danger-bg",
      "danger-contrast",
      "focus-ring",
      "backdrop-scrim",
      "density-scale",
    ]) {
      expect(root).toContain(`--${name}:`);
    }
    expect(dark).toContain(":root:not([data-theme=\"light\"])");
    expect(dark).toContain(':root[data-theme="dark"]');
    expect(root).toContain("--space: calc(4px * var(--density-scale));");
    expect(root).toContain("--row-height: 28px;");
    expect(root).toContain("--field-height: calc(32px * var(--density-scale));");
    expect(root).toContain("--button-height: calc(30px * var(--density-scale));");
    const compact = tokens.match(/:root\[data-density="compact"\]\s*\{([^}]*)\}/s)?.[1] ?? "";
    expect(compact).toContain("--density-scale: 0.875;");
    expect(compact).toContain("--row-height: 24.5px;");
  });

  it("uses a semantic border width for workspace editor surfaces", () => {
    const tokens = read("./tokens.css");
    const root = tokens.match(/:root\s*\{([^}]*)\}/s)?.[1] ?? "";
    const components = read("./components.css");
    expect(root).toContain("--border-width:");
    expect(components).toMatch(/\.layout-editor\s*\{[^}]*border:\s*var\(--border-width\) solid var\(--border-subtle\)/s);
  });

  it("uses contrast-validated theme colors for hover states", () => {
    const components = read("./components.css");
    const primaryHover = components.match(/\.button\[data-kind="primary"\]:hover\s*\{([^}]*)\}/)?.[1] ?? "";
    const linkHover = components.match(/\.link-button:hover\s*\{([^}]*)\}/)?.[1] ?? "";

    expect(primaryHover).toContain("background: var(--accent)");
    expect(primaryHover).toContain("border-color: var(--accent)");
    expect(primaryHover).toContain("color: var(--accent-contrast)");
    expect(linkHover).toContain("color: var(--accent)");
  });

  it("uses the themed accent for editor and Live Preview link hovers", () => {
    const editor = read("./editor.css");
    const actionHover = editor.match(/\.editor-action\[data-kind="link"\]:hover\s*\{([^}]*)\}/)?.[1] ?? "";
    const livePreviewHover = editor.match(/\.editor \.cm-lp-link:hover\s*\{([^}]*)\}/)?.[1] ?? "";

    expect(actionHover).toContain("color: var(--accent);");
    expect(livePreviewHover).toContain("color: var(--accent);");
  });
});
