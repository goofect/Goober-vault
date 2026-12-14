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
    expect(dark).toContain(':root:not([data-color-scheme="light"]):not([data-theme="light"])');
    expect(dark).toContain(':root[data-color-scheme="dark"]');
    expect(dark).toContain(':root:not([data-color-scheme])[data-theme="dark"]');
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

describe("default theme contrast (WCAG 2.1 AA)", () => {
  const channel = (hex, at) => parseInt(hex.slice(at, at + 2), 16) / 255;
  const luminance = (hex) => {
    const [r, g, b] = [1, 3, 5].map((at) => channel(hex, at)).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const ratio = (a, b) => {
    const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
  };
  /** Blend a translucent tint (as the selection token is) over an opaque surface. */
  const over = (tint, alpha, surface) => `#${[1, 3, 5].map((at) => Math.round(channel(tint, at) * 255 * alpha + channel(surface, at) * 255 * (1 - alpha)).toString(16).padStart(2, "0")).join("")}`;
  const hexes = (block) => Object.fromEntries([...block.matchAll(/--([\w-]+)\s*:\s*(#[0-9a-fA-F]{6})\b/g)].map((m) => [m[1], m[2]]));
  const alphaOf = (block) => Number(block.match(/--selection:\s*rgb\([^/]*\/\s*([\d.]+)\)/)?.[1]);

  const light = read("./tokens.css").match(/:root\s*\{([^}]*)\}/s)[1];
  const dark = read("./tokens-dark.css").match(/:root\[data-color-scheme="dark"\][^{]*\{([^}]*)\}/s)[1];
  const themes = { light: [hexes(light), alphaOf(light)], dark: [{ ...hexes(light), ...hexes(dark) }, alphaOf(dark)] };

  for (const [name, [t, alpha]] of Object.entries(themes)) {
    it(`meets 4.5:1 for text and 3:1 for controls in the ${name} theme`, () => {
      const selected = over(t["accent"], alpha, t["surface-elevated"]);
      const surfaces = [t["surface-base"], t["surface-elevated"], t["surface-overlay"], t["code-bg"], selected];
      for (const surface of surfaces) {
        expect(ratio(t["text-primary"], surface), `text-primary on ${surface}`).toBeGreaterThanOrEqual(4.5);
        expect(ratio(t["text-secondary"], surface), `text-secondary on ${surface}`).toBeGreaterThanOrEqual(4.5);
      }
      for (const surface of [t["surface-base"], t["surface-elevated"], t["surface-overlay"]]) {
        expect(ratio(t["accent"], surface), `accent text on ${surface}`).toBeGreaterThanOrEqual(4.5);
        expect(ratio(t["danger"], surface), `danger text on ${surface}`).toBeGreaterThanOrEqual(4.5);
        // Focus ring and the edge of a text field are non-text contrast (1.4.11).
        expect(ratio(t["border-control"], surface), `border-control on ${surface}`).toBeGreaterThanOrEqual(3);
      }
      expect(ratio(t["accent"], selected), "focus ring on the selected row").toBeGreaterThanOrEqual(3);
      expect(ratio(t["accent-contrast"], t["accent"]), "badge and primary button text").toBeGreaterThanOrEqual(4.5);
      expect(ratio(t["danger"], t["danger-bg"]), "danger text on its tint").toBeGreaterThanOrEqual(4.5);
      expect(ratio(t["danger-contrast"], t["danger-bg"]), "banner text").toBeGreaterThanOrEqual(4.5);
    });
  }
});
