// @vitest-environment jsdom
import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (name) => readFileSync(new URL(name, import.meta.url), "utf8");

function colorToken(block, name) {
  const value = block.match(new RegExp(`--${name}:\\s*(#[\\da-f]{6})\\s*;`, "i"))?.[1];
  if (!value) throw new Error(`Missing color token ${name}`);
  return value;
}

function luminance(hex) {
  const channels = hex.slice(1).match(/../g).map((channel) => Number.parseInt(channel, 16) / 255)
    .map((channel) => channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4);
  return channels[0] * 0.2126 + channels[1] * 0.7152 + channels[2] * 0.0722;
}

function contrastRatio(left, right) {
  const values = [luminance(left), luminance(right)].sort((a, b) => b - a);
  return (values[0] + 0.05) / (values[1] + 0.05);
}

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

  it("gives a note with a theme of its own every base token again, under that theme's own", () => {
    // Each block is the root's too, so a token added to one cannot be missed for the other.
    expect(read("./tokens.css")).toContain("[data-note-theme], :root {\n  color-scheme: light;");
    const dark = read("./tokens-dark.css");
    for (const root of [':root:not([data-theme="light"])', ':root[data-theme="dark"]']) {
      expect(dark).toContain(`:where(${root}) [data-note-theme], ${root} {`);
    }
  });

  it("declares the app layer order before the Tailwind reference and layered files", () => {
    const index = read("./index.css");
    const order = "@layer reset, tokens, shell, editor, plugin, theme-parts, theme-css, user-override, looks;";
    expect(index.indexOf(order)).toBeGreaterThanOrEqual(0);
    expect(index.indexOf(order)).toBeLessThan(index.indexOf('@reference "tailwindcss";'));
    expect(index).toContain('@import "./controls.css" layer(reset);');
    expect(index).toContain('@import "./tokens.css" layer(tokens);');
    expect(index).toContain('@import "./tokens-dark.css" layer(tokens);');
    expect(index).toContain('@import "./components.css" layer(shell);');
    expect(index).toContain('@import "./editor.css" layer(editor);');
    expect(index).not.toContain('@import "tailwindcss"');

    const components = read("./components.css");
    expect(components).toContain("[data-dialog]::backdrop { background: var(--backdrop-scrim); }");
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
    expect(root).toContain("--row-height: 30px;");
    expect(root).toContain("--field-height: calc(32px * var(--density-scale));");
    expect(root).toContain("--button-height: calc(30px * var(--density-scale));");
    const compact = tokens.match(/:root\[data-density="compact"\]\s*\{([^}]*)\}/s)?.[1] ?? "";
    expect(compact).toContain("--density-scale: 0.875;");
    expect(compact).toContain("--row-height: 26.25px;");
  });

  it("uses a semantic border width for workspace editor surfaces", () => {
    const tokens = read("./tokens.css");
    const root = tokens.match(/:root\s*\{([^}]*)\}/s)?.[1] ?? "";
    const editor = read("../features/workspace/layoutEditor.css");
    expect(root).toContain("--border-width:");
    expect(editor).toMatch(/\.layout-editor\s*\{[^}]*border:\s*var\(--border-width\) solid var\(--border-subtle\)/s);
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

  it("uses semantic tokens for three-way compare preview size, spacing, and color", () => {
    const tokens = read("./tokens.css");
    const index = read("./index.css");
    const panel = read("../features/editor/threeWay.css");

    expect(panel).toContain("color: var(--text-secondary);");
    expect(panel).toContain("color: var(--danger);");
    expect(panel.replace(/max-height: [^;]*;/g, "")).not.toMatch(/(?:#[\da-f]{3,8}\b|rgba?\(|\b\d+(?:px|rem|em)\b)/i);
    expect(index).toContain("--spacing: var(--space);");
    expect(index).toContain("--color-fg-muted: var(--text-secondary);");
    expect(index).toContain("--color-danger: var(--danger);");
  });

  // jsdom lays nothing out: these are the rules that keep the conflict choices on screen.
  it("lets a long conflict scroll inside part of the pane, with the confirm button staying in view", () => {
    const editor = read("./editor.css");
    const banner = editor.match(/\n\.editor-banner \{([^}]*)\}/)?.[1] ?? "";
    const footer = read("../features/editor/threeWay.css").match(/\.editor-three-way-footer \{([^}]*)\}/)?.[1] ?? "";
    expect(banner).toContain("max-height: 60%;");
    expect(banner).toContain("overflow-auto");
    expect(footer).toContain("position: sticky;");
    // Flush with the banner's edge, past its padding.
    expect(banner).toContain("padding-block: calc(2.5 * var(--space));");
    expect(footer).toContain("bottom: calc(-2.5 * var(--space));");
  });

  it("keeps compare text and focus colors readable in both themes", () => {
    const lightTokens = read("./tokens.css");
    const darkTokens = read("./tokens-dark.css");
    const light = lightTokens.match(/:root\s*\{([^}]*)\}/s)?.[1] ?? "";
    const dark = darkTokens.match(/:root\[data-theme="dark"\]\s*\{([^}]*)\}/s)?.[1] ?? "";
    const themes = [["light", light], ["dark", dark]];
    const components = read("./components.css");

    expect(light).toContain("--focus-ring: 2px solid var(--accent);");
    expect(components).toContain(":focus-visible { outline: var(--focus-ring);");

    for (const [theme, values] of themes) {
      for (const background of ["surface-base", "surface-elevated"]) {
        for (const foreground of ["text-primary", "text-secondary", "danger"]) {
          expect(contrastRatio(colorToken(values, foreground), colorToken(values, background)), `${foreground} on ${background} in ${theme}`)
            .toBeGreaterThanOrEqual(4.5);
        }
      }
      expect(contrastRatio(colorToken(values, "accent"), colorToken(values, "surface-base")), `focus ring in ${theme}`)
        .toBeGreaterThanOrEqual(3);
    }
  });

  it("keeps query list and tree geometry on density-aware tokens", () => {
    const tokens = read("./workspace.css");
    const list = tokens.match(/\.query-list-option\s*\{([^}]*)\}/s)?.[1] ?? "";
    const tree = tokens.match(/\.query-tree-item\s*\{([^}]*)\}/s)?.[1] ?? "";
    const listSource = read("../features/views/QueryList.tsx");
    const treeSource = read("../features/views/QueryTree.tsx");

    expect(tokens).toContain("--list-row-height: 64px;");
    expect(tokens).toContain("--tree-row-height: 44px;");
    expect(list).toContain("height: var(--list-row-height);");
    expect(tree).toContain("height: var(--tree-row-height);");
    expect(`${list}\n${tree}`.replace(/grid-template-columns:[^;]*;/g, "")).not.toMatch(/\b\d+(?:px|rem|em)\b/i);
    expect(listSource).not.toMatch(/\|\|\s*64\b/);
    expect(treeSource).toContain("--tree-row-height");
    expect(treeSource).not.toContain("estimateSize: () => 44");
    expect(tokens.match(/:root\[data-density="compact"\]\s*\{([^}]*)\}/s)?.[1]).toContain("--list-row-height: 56px;");
    expect(tokens.match(/:root\[data-density="compact"\]\s*\{([^}]*)\}/s)?.[1]).toContain("--tree-row-height: 38.5px;");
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
  const dark = read("./tokens-dark.css").match(/:root\[data-theme="dark"\]\s*\{([^}]*)\}/s)[1];
  const selectionShare = Number(light.match(/--text-selection:\s*color-mix\(in srgb, var\(--accent\) (\d+)%, transparent\)/)?.[1]) / 100;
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
      for (const surface of [t["surface-base"], t["surface-elevated"], t["surface-overlay"]]) {
        expect(ratio(t["ornament"], surface), `marks on ${surface}`).toBeGreaterThanOrEqual(3);
      }
      expect(ratio(t["accent"], selected), "focus ring on the selected row").toBeGreaterThanOrEqual(3);
      expect(ratio(t["accent-contrast"], t["accent"]), "badge and primary button text").toBeGreaterThanOrEqual(4.5);
      expect(ratio(t["danger"], t["danger-bg"]), "danger text on its tint").toBeGreaterThanOrEqual(4.5);
      expect(ratio(t["danger-contrast"], t["danger-bg"]), "banner text").toBeGreaterThanOrEqual(4.5);
    });

    it(`keeps selected text in a note at 4.5:1 or more in the ${name} theme`, () => {
      const selected = over(t["accent"], selectionShare, t["surface-base"]);
      for (const text of ["text-primary", "text-secondary", "accent", "danger"]) {
        expect(ratio(t[text], selected), `${text} on ${selected}`).toBeGreaterThanOrEqual(4.5);
      }
      expect(selected, "a selection that shows").not.toBe(t["surface-base"]);
    });
  }
});

describe("the app's own typefaces", () => {
  const faces = [...`${read("./fonts.css")}${read("./fonts-more.css")}`.matchAll(/@font-face\s*\{([^}]*)\}/g)].map((match) => match[1]);
  it("ship with the app, with their licenses", () => {
    for (const face of faces) {
      const file = face.match(/url\("([^"]+)"\)/)?.[1];
      expect(read(`../../node_modules/${file}`).length, file).toBeGreaterThan(0);
    }
    const licenses = read("../../public/font-licenses.txt");
    expect(licenses.match(/SIL OPEN FONT LICENSE Version 1\.1/g)).toHaveLength(2);
  });

  it("cover the weights of text and of headings", () => {
    const has = (name, weight) => faces.some((face) => face.includes(`"${name}"`) && face.includes(`font-weight: ${weight}`) && face.includes("-latin-"));
    for (const [name, weights] of [["IBM Plex Mono", [400, 600]], ["Poppins", [600, 700]]]) {
      for (const weight of weights) expect(has(name, weight), `${name} ${weight}`).toBe(true);
    }
  });
});

describe("component styles", () => {
  const sheets = readdirSync("src", { recursive: true })
    .map((name) => String(name).replaceAll("\\", "/"))
    .filter((name) => name.endsWith(".css") && !/^styles\/tokens[^/]*\.css$/.test(name))
    .flatMap((name) =>
      readFileSync(`src/${name}`, "utf8")
        .replace(/\/\*[\s\S]*?\*\//g, "")
        .split("\n")
        .map((line) => ({ name, line })),
    );

  it("take their colors from tokens", () => {
    // The color picker draws the colors themselves, so it is the one exception.
    const literal = /#(?:[\da-f]{8}|[\da-f]{6}|[\da-f]{3,4})\b|\b(?:rgba?|hsla?|oklch|oklab)\(/i;
    const found = sheets.filter(({ name, line }) => literal.test(line) && !(name === "features/looks/looks.css" && /^\s*\.look-/.test(line)));
    expect(found).toEqual([]);
  });

  it("keep a board card inside the height the list gives it", () => {
    // Cards are placed one card height apart, so padding and border must not add to it.
    const card = sheets.find(({ line }) => /^\s*\.workspace-board-card \{/.test(line));
    expect(card.line).toContain("box-sizing: border-box;");
    expect(card.line).toContain("height: calc(var(--workspace-board-card-height) - var(--space));");
  });

  it("let a shown icon name set the width of its button", () => {
    // Buttons with a fixed width are in the shell and editor layers, and any later layer wins over them.
    const css = read("../features/icons/tooltip.css");
    expect(css.slice(0, css.indexOf("[data-icon-names]")).match(/@layer ([\w-]+)/g).at(-1)).toBe("@layer theme-parts");
  });

  it("take their high layers from the layer tokens", () => {
    expect(sheets.filter(({ line }) => /z-index:\s*\d{2,}/.test(line) && !/property-inspector/.test(line))).toEqual([]);
  });
});
