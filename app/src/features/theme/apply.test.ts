// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest provides Node's built-in filesystem module at test runtime.
import { readFileSync } from "node:fs";
import { createRoot } from "solid-js";
import { render } from "solid-js/web";
import { host, type ThemeLoad } from "../../host";
import { onAppearanceChange } from "../../state/appearance";
import { applyTheme, applyThemeForGeneration, dressOf, loadActiveTheme, noteThemes, showNoteThemes } from "./apply";
import { ThemeDiagnostics } from "./ThemeDiagnostics";
import "../../styles/tokens.css";

const editorCss = readFileSync("src/styles/editor.css", "utf8");

const theme = (themeId: string | null, cssVariables: Record<string, string>): ThemeLoad => ({
  theme_id: themeId,
  css_variables: cssVariables,
  diagnostics: [],
});

afterEach(() => {
  applyTheme(null);
  showNoteThemes([]);
  vi.restoreAllMocks();
  document.getElementById("active-theme-tokens")?.remove();
  document.getElementById("editor-test-styles")?.remove();
  document.documentElement.removeAttribute("data-active-theme");
  document.documentElement.removeAttribute("style");
});

describe("active theme application", () => {
  it("applies validated tokens through the tokens layer and one root attribute", () => {
    applyTheme(theme("paper", { "--surface-base": "#faf8f5", "--accent": "#2b5b84" }));

    const root = document.documentElement;
    expect(root.getAttribute("data-active-theme")).toBe("paper");
    expect(root.getAttribute("style")).toBeNull();
    const style = document.getElementById("active-theme-tokens") as HTMLStyleElement;
    const layer = style.sheet!.cssRules[0] as CSSGroupingRule;
    const rule = layer.cssRules[0] as CSSStyleRule;
    expect(style.sheet!.cssRules[0].cssText).toContain("@layer tokens");
    expect(rule.style.getPropertyValue("--surface-base")).toBe("#faf8f5");
    expect(rule.style.getPropertyValue("--accent")).toBe("#2b5b84");
  });

  it("flags what a theme paints and clears the flags with the theme", () => {
    applyTheme({ ...theme("paper", { "--blur": "blur(8px)", "--accent": "#2b5b84" }), dark_css_variables: { "--space-paint": "#101418" } });
    expect(document.documentElement.dataset.materials?.split(" ").sort()).toEqual(["blur", "space"]);

    applyTheme(theme("paper", { "--accent": "#2b5b84" }));
    expect(document.documentElement.dataset.materials).toBeUndefined();
  });

  it("flags what a theme says about parts of the window, so only those rules apply", () => {
    applyTheme({ ...theme("paper", { "--tab-size": "13px", "--space-unit": "4px" }), dark_css_variables: { "--bar-ink": "#eeeeee" } });
    expect(document.documentElement.dataset.themeParts?.split(" ").sort()).toEqual(["bar-ink", "tab-size"]);
    expect([dressOf("bar"), dressOf("menu")]).toEqual([
      { "data-own-colors": "", "data-own-size": undefined },
      { "data-own-colors": undefined, "data-own-size": undefined },
    ]);

    applyTheme(theme("paper", { "--accent": "#2b5b84" }));
    expect(document.documentElement.dataset.themeParts).toBeUndefined();
  });

  it("flags the words a theme chooses, and has the long lists measure their rows again", () => {
    const measure = vi.fn();
    const stop = createRoot((dispose) => { onAppearanceChange(measure); return dispose; });
    applyTheme(theme("paper", { "--lines": "ruled", "--chosen-mark": "underline", "--row-height": "26px" }));
    expect(document.documentElement.dataset.materials?.split(" ").sort()).toEqual(["chosen-mark-underline", "lines-ruled"]);
    expect(measure).toHaveBeenCalledTimes(1);

    applyTheme(null);
    expect(document.documentElement.dataset.materials).toBeUndefined();
    expect(measure).toHaveBeenCalledTimes(2);
    stop();
  });

  it("gives a theme's light and dark colors each to their own appearance", () => {
    applyTheme({
      ...theme("paper", { "--text-size": "13px" }),
      light_css_variables: { "--surface-base": "#ffffff" },
      dark_css_variables: { "--surface-base": "#101418" },
    });
    // jsdom does not cascade rules inside a layer, so the rules themselves are read.
    const rules = () => {
      const style = document.getElementById("active-theme-tokens") as HTMLStyleElement;
      return [...(style.sheet!.cssRules[0] as CSSGroupingRule).cssRules].map((rule) => rule.cssText.replace(/\s+/g, " "));
    };
    const [shared, light, systemLight, dark, systemDark, ...rest] = rules();
    expect(rest).toEqual([]);
    expect(shared).toContain("--text-size: 13px");
    expect(shared).not.toContain("--surface-base");
    expect(light).toMatch(/^:root\[data-active-theme\]\[data-theme="light"\] \{ --surface-base: #ffffff/);
    expect(dark).toMatch(/^:root\[data-active-theme\]\[data-theme="dark"\] \{ --surface-base: #101418/);
    expect(systemLight).toMatch(/^@media \(prefers-color-scheme: light\) \{ ?:root\[data-active-theme\]:not\(\[data-theme\]\) \{ --surface-base: #ffffff/);
    expect(systemDark).toMatch(/^@media \(prefers-color-scheme: dark\) \{ ?:root\[data-active-theme\]:not\(\[data-theme\]\) \{ --surface-base: #101418/);

    applyTheme(theme("paper", { "--accent": "#2b5b84" }));
    expect((document.getElementById("active-theme-tokens") as HTMLStyleElement).sheet!.cssRules[0]!.cssText).not.toContain("#101418");
  });

  it("draws a note's theme inside that note alone, each appearance's colors with the window's", () => {
    applyTheme(theme("window", { "--accent": "#224466" }));
    showNoteThemes([
      { ...theme("paper", { "--radius": "3px", "--link-style": "text" }), light_css_variables: { "--surface-base": "#ffffff" }, dark_css_variables: { "--surface-base": "#101418" } },
      theme("plain", {}),
    ]);
    expect([...noteThemes()]).toEqual([["paper", "link-style-text"], ["plain", ""]]);
    // The window keeps its own theme and flags.
    expect(document.documentElement.getAttribute("data-active-theme")).toBe("window");
    expect(document.documentElement.dataset.materials).toBeUndefined();

    const rules = () => {
      const style = document.getElementById("note-theme-tokens") as HTMLStyleElement;
      return [...(style.sheet!.cssRules[0] as CSSGroupingRule).cssRules].map((rule) => rule.cssText.replace(/\s+/g, " "));
    };
    const at = '\\[data-note-theme="paper"\\]';
    for (const [rule, selector, value] of [
      [0, `:root ${at}`, "--radius: 3px"],
      [1, `:root\\[data-theme="light"\\] ${at}`, "--surface-base: #ffffff"],
      [2, `@media \\(prefers-color-scheme: light\\) \\{ ?:root:not\\(\\[data-theme\\]\\) ${at}`, "--surface-base: #ffffff"],
      [3, `:root\\[data-theme="dark"\\] ${at}`, "--surface-base: #101418"],
    ] as const) {
      expect(rules()[rule]).toMatch(new RegExp(`^${selector} \\{ ${value}`));
    }
    showNoteThemes([]);
    expect([noteThemes().size, rules().length]).toEqual([0, 0]);
  });

  it("sets the error banner message color from its contrast token", () => {
    applyTheme(theme("paper", { "--text-primary": "#1f1d1a" }));
    const editorStyles = document.createElement("style");
    editorStyles.id = "editor-test-styles";
    editorStyles.textContent = editorCss;
    document.head.append(editorStyles);

    const banner = document.createElement("div");
    banner.className = "editor-banner";
    const message = document.createElement("p");
    const checkAgain = document.createElement("button");
    checkAgain.className = "editor-action";
    checkAgain.dataset.kind = "link";
    banner.append(message, checkAgain);
    document.body.append(banner);

    expect(document.documentElement.getAttribute("data-active-theme")).toBe("paper");
    expect(getComputedStyle(message).color).toBe("var(--danger-contrast)");
    expect(getComputedStyle(checkAgain).color).toBe("var(--danger-contrast)");

    banner.remove();
  });

  it("applies theme typography, since editor line boxes are fixed lengths (D102)", () => {
    applyTheme(
      theme("paper", {
        "--text-size": "24px",
        "--font-text": '"Avenir Next", sans-serif',
        "--accent": "#2b5b84",
      }),
    );

    const style = document.getElementById("active-theme-tokens") as HTMLStyleElement;
    const layer = style.sheet!.cssRules[0] as CSSGroupingRule;
    const rule = layer.cssRules[0] as CSSStyleRule;
    expect(document.documentElement.getAttribute("data-active-theme")).toBe("paper");
    expect(rule.style.getPropertyValue("--text-size")).toBe("24px");
    expect(rule.style.getPropertyValue("--font-text")).toBe('"Avenir Next", sans-serif');
    expect(rule.style.getPropertyValue("--accent")).toBe("#2b5b84");
  });

  it("removes the selected theme and restores base tokens on fallback", () => {
    applyTheme(theme("paper", { "--surface-base": "#faf8f5" }));
    applyTheme(theme(null, {}));

    expect(document.documentElement.hasAttribute("data-active-theme")).toBe(false);
    expect(document.getElementById("active-theme-tokens")).toBeNull();
    expect(document.documentElement.getAttribute("style")).toBeNull();
  });

  it("does not apply an older vault theme response or its fallback", () => {
    expect(applyThemeForGeneration(theme("current", { "--accent": "#224466" }), 2, 2)).toBe(true);

    expect(applyThemeForGeneration(theme("previous", { "--accent": "#884422" }), 1, 2)).toBe(false);
    expect(applyThemeForGeneration(null, 1, 2)).toBe(false);
    expect(document.documentElement.getAttribute("data-active-theme")).toBe("current");
    const style = document.getElementById("active-theme-tokens") as HTMLStyleElement;
    const layer = style.sheet!.cssRules[0] as CSSGroupingRule;
    const rule = layer.cssRules[0] as CSSStyleRule;
    expect(rule.style.getPropertyValue("--accent")).toBe("#224466");
  });

  it("keeps the latest theme when overlapping loads complete out of order", async () => {
    let resolveOlder!: (theme: ThemeLoad) => void;
    let resolveNewer!: (theme: ThemeLoad) => void;
    const older = new Promise<ThemeLoad>((resolve) => { resolveOlder = resolve; });
    const newer = new Promise<ThemeLoad>((resolve) => { resolveNewer = resolve; });
    vi.spyOn(host, "themeActive").mockReturnValueOnce(older).mockReturnValueOnce(newer);

    const olderLoad = loadActiveTheme();
    const newerLoad = loadActiveTheme(true);
    resolveNewer(theme("current", { "--accent": "#224466" }));
    await newerLoad;
    resolveOlder(theme("previous", { "--accent": "#884422" }));
    await olderLoad;

    expect(document.documentElement.getAttribute("data-active-theme")).toBe("current");
    const style = document.getElementById("active-theme-tokens") as HTMLStyleElement;
    const layer = style.sheet!.cssRules[0] as CSSGroupingRule;
    const rule = layer.cssRules[0] as CSSStyleRule;
    expect(rule.style.getPropertyValue("--accent")).toBe("#224466");
  });

  it("shows Rust theme validation warnings in the Problems panel list", async () => {
    const container = document.createElement("div");
    document.body.append(container);
    const dispose = render(() => ThemeDiagnostics(), container);
    vi.spyOn(host, "themeActive").mockResolvedValue({
      theme_id: null,
      css_variables: {},
      diagnostics: [{
        path: ".notes-app/themes/paper.tokens.json",
        kind: "contrast",
        severity: "warning",
        message: "Theme contrast is below 4.5:1. Base tokens are in use.",
      }],
    });

    try {
      await loadActiveTheme(true);

      expect(container.querySelector('[aria-label="Theme warnings"]')?.textContent).toContain("Theme contrast is below");
      expect(container.textContent).toContain(".notes-app/themes/paper.tokens.json");
      expect(container.textContent).toContain("Base tokens are in use.");
    } finally {
      dispose();
      container.remove();
    }
  });
});
