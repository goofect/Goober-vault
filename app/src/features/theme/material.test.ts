// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest provides Node's built-in filesystem module at test runtime.
import { readFileSync } from "node:fs";
import { host } from "../../host";
import {
  chromeTint,
  contrastRatio,
  materialBackdropRange,
  MATERIAL_CONTRAST_MINIMUM,
  parseComputedRgb,
  refreshWindowMaterial,
  showWindowMaterial,
  type Rgb,
} from "./material";

const hex = (value: string): Rgb => [
  Number.parseInt(value.slice(1, 3), 16) / 255,
  Number.parseInt(value.slice(3, 5), 16) / 255,
  Number.parseInt(value.slice(5, 7), 16) / 255,
];

// The shipped light and dark chrome tokens (styles/tokens.css, styles/tokens-dark.css).
const light = { surface: hex("#f5e6dd"), texts: [hex("#25202f"), hex("#5f5460")] };
const dark = { surface: hex("#2f2633"), texts: [hex("#f4eae3"), hex("#bfb0b8")] };

const over = (top: Rgb, alpha: number, backdrop: number): Rgb =>
  top.map((channel) => channel * alpha + backdrop * (1 - alpha)) as unknown as Rgb;

afterEach(() => {
  vi.restoreAllMocks();
  showWindowMaterial("none");
});

describe("chrome tint over a native material", () => {
  it("keeps text at 4.5:1 over every backdrop the material can show", () => {
    for (const material of ["vibrancy", "mica", "acrylic"] as const) {
      for (const osDark of [false, true]) {
        for (const theme of [light, dark]) {
          const range = materialBackdropRange(material, osDark);
          const tint = chromeTint(theme.surface, theme.texts, range);
          for (let step = 0; step <= 20; step++) {
            const backdrop = range[0] + (range[1] - range[0]) * step / 20;
            for (const text of theme.texts) {
              expect(contrastRatio(over(theme.surface, tint, backdrop), text)).toBeGreaterThanOrEqual(MATERIAL_CONTRAST_MINIMUM);
            }
          }
        }
      }
    }
  });

  it("lets the material through when the theme matches the OS appearance", () => {
    expect(chromeTint(light.surface, light.texts, materialBackdropRange("mica", false))).toBeLessThan(1);
    expect(chromeTint(dark.surface, dark.texts, materialBackdropRange("vibrancy", true))).toBeLessThan(1);
  });

  it("falls back to opaque chrome when no tint keeps the text readable", () => {
    // Mid-grey text on a mid-grey surface fails even when opaque, so no step passes.
    expect(chromeTint(hex("#777777"), [hex("#888888")], [0, 1])).toBe(1);
  });

  it("reads only opaque rgb colours from computed styles", () => {
    expect(parseComputedRgb("rgb(255, 0, 51)")).toEqual([1, 0, 0.2]);
    expect(parseComputedRgb("rgba(0, 0, 0, 1)")).toEqual([0, 0, 0]);
    expect(parseComputedRgb("rgb(0 0 0 / 50%)")).toBeNull();
    expect(parseComputedRgb("oklch(0.5 0.1 200)")).toBeNull();
  });
});

describe("showing the applied material", () => {
  it("marks the root only while the window shows a material", () => {
    showWindowMaterial("mica");
    const root = document.documentElement;
    expect(root.getAttribute("data-window-material")).toBe("mica");
    // jsdom does not resolve var() in computed colours, so the contrast fallback keeps it opaque.
    expect(root.style.getPropertyValue("--window-material-tint")).toBe("100%");

    showWindowMaterial("none");
    expect(root.hasAttribute("data-window-material")).toBe(false);
    expect(root.style.getPropertyValue("--window-material-tint")).toBe("");
  });

  it("uses the theme's chrome colours to choose the tint", () => {
    const colours: Record<string, string> = {
      "var(--surface-elevated)": "rgb(245, 230, 221)",
      "var(--text-primary)": "rgb(37, 32, 47)",
      "var(--text-secondary)": "rgb(95, 84, 96)",
    };
    vi.spyOn(window, "getComputedStyle").mockImplementation((element) => ({
      color: colours[(element as HTMLElement).style.color] ?? "",
    }) as CSSStyleDeclaration);
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    showWindowMaterial("vibrancy");
    const tint = document.documentElement.style.getPropertyValue("--window-material-tint");
    expect(tint).toBe(`${Math.round(chromeTint(light.surface, light.texts, materialBackdropRange("vibrancy", false)) * 100)}%`);
    expect(tint).not.toBe("100%");
    vi.unstubAllGlobals();
  });

  it("shows what the shell reports, and no material when the shell cannot answer", async () => {
    vi.spyOn(host, "windowMaterialRefresh").mockResolvedValueOnce("acrylic");
    await refreshWindowMaterial();
    expect(document.documentElement.getAttribute("data-window-material")).toBe("acrylic");

    vi.spyOn(console, "error").mockImplementation(() => {});
    vi.spyOn(host, "windowMaterialRefresh").mockRejectedValueOnce(new Error("no window"));
    await refreshWindowMaterial();
    expect(document.documentElement.hasAttribute("data-window-material")).toBe(false);
  });

  it("keeps editor and reading surfaces opaque in the chrome rules", () => {
    const css = readFileSync("src/styles/materials.css", "utf8");
    expect(css).toMatch(/\[data-panel-kind="editor"\][^{]*\{[^}]*var\(--surface-base\)/s);
    expect(css).toMatch(/\[data-part="main"\]\s*\{[^}]*var\(--surface-base\)/s);
    expect(css).not.toContain("--window-material:");
  });
});
