// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest provides Node's built-in filesystem module at test runtime.
import { readFileSync } from "node:fs";
import { render } from "solid-js/web";
import { host, type ThemeLoad } from "../../host";
import { commands } from "../../commands";
import { applyTheme, applyThemeForGeneration, loadActiveTheme } from "./apply";
import { ThemeDiagnostics } from "./ThemeDiagnostics";
import "../../styles/tokens.css";

const editorCss = readFileSync("src/styles/editor.css", "utf8");
const toggleTheme = commands.find((command) => command.id === "toggle-theme")!.run;

const theme = (themeId: string | null, cssVariables: Record<string, string>): ThemeLoad => ({
  theme_id: themeId,
  css_variables: cssVariables,
  diagnostics: [],
});

afterEach(() => {
  applyTheme(null);
  vi.restoreAllMocks();
  document.getElementById("active-theme-tokens")?.remove();
  document.getElementById("editor-test-styles")?.remove();
  document.documentElement.removeAttribute("data-theme");
  document.documentElement.removeAttribute("data-color-scheme");
  document.documentElement.removeAttribute("data-active-theme");
  document.documentElement.removeAttribute("style");
});

describe("active theme application", () => {
  it("applies validated tokens through the tokens layer and one root attribute", () => {
    applyTheme(theme("paper", { "--surface-base": "#faf8f5", "--accent": "#2b5b84" }));

    const root = document.documentElement;
    expect(root.getAttribute("data-theme")).toBe("paper");
    expect(root.getAttribute("data-active-theme")).toBe("paper");
    expect(root.getAttribute("style")).toBeNull();
    const style = document.getElementById("active-theme-tokens") as HTMLStyleElement;
    const layer = style.sheet!.cssRules[0] as CSSGroupingRule;
    const rule = layer.cssRules[0] as CSSStyleRule;
    expect(style.sheet!.cssRules[0].cssText).toContain("@layer tokens");
    expect(rule.style.getPropertyValue("--surface-base")).toBe("#faf8f5");
    expect(rule.style.getPropertyValue("--accent")).toBe("#2b5b84");
  });

  it("keeps the active theme hook stable while switching the color scheme", () => {
    applyTheme(theme("paper", { "--accent": "#2b5b84" }));
    document.documentElement.dataset.colorScheme = "light";

    toggleTheme();
    expect(document.documentElement.dataset.theme).toBe("paper");
    expect(document.documentElement.dataset.colorScheme).toBe("dark");

    toggleTheme();
    expect(document.documentElement.dataset.theme).toBe("paper");
    expect(document.documentElement.dataset.colorScheme).toBe("light");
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

  it("defers theme typography until the rendered Live Preview probe passes", () => {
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
    expect(rule.style.getPropertyValue("--text-size")).toBe("");
    expect(rule.style.getPropertyValue("--font-text")).toBe("");
    expect(rule.style.getPropertyValue("--accent")).toBe("#2b5b84");

    // The probe opts in; without this it would measure unchanged typography.
    applyTheme(theme("paper", { "--text-size": "24px" }), { typography: true });
    const probeRule = (layer.cssRules[0] as CSSStyleRule).style;
    expect(probeRule.getPropertyValue("--text-size")).toBe("24px");
  });

  it("removes the selected theme and restores base tokens on fallback", () => {
    applyTheme(theme("paper", { "--surface-base": "#faf8f5" }));
    applyTheme(theme(null, {}));

    expect(document.documentElement.hasAttribute("data-active-theme")).toBe(false);
    expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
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

  it("shows Rust theme validation warnings in the app diagnostics surface", async () => {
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

      expect(container.querySelector(".theme-status-diagnostics")?.textContent).toContain("theme warning");
      expect(container.textContent).toContain(".notes-app/themes/paper.tokens.json");
      expect(container.textContent).toContain("Base tokens are in use.");
    } finally {
      dispose();
      container.remove();
    }
  });
});
