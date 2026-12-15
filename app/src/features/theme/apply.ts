import { createSignal } from "solid-js";
import { host } from "../../host";
import type { ThemeDiagnostic, ThemeLoad } from "../../host";
import { refreshWindowMaterial } from "./material";

const STYLE_ID = "active-theme-tokens";
const SELECTOR = ":root[data-active-theme]";
let themeLoadGeneration = 0;
const [activeThemeWarnings, setActiveThemeWarnings] = createSignal<ThemeDiagnostic[]>([]);

export function currentThemeWarnings(): ThemeDiagnostic[] {
  return activeThemeWarnings();
}

function tokenRule(style: HTMLStyleElement): CSSStyleRule {
  const sheet = style.sheet;
  if (!sheet) throw new Error("The active theme stylesheet is unavailable.");
  if (sheet.cssRules.length === 0) sheet.insertRule("@layer tokens {}", 0);
  const layer = sheet.cssRules[0] as CSSGroupingRule;
  if (layer.cssRules.length === 0) layer.insertRule(`${SELECTOR} {}`, 0);
  return layer.cssRules[0] as CSSStyleRule;
}

/** Installs Rust-validated tokens in the tokens layer, then selects them with one root attribute. */
export function applyTheme(theme: ThemeLoad | null, { typography = false } = {}): void {
  setActiveThemeWarnings(
    theme?.diagnostics.filter((issue) => issue.severity === "warning") ?? [],
  );
  const root = document.documentElement;
  if (!theme?.theme_id || Object.keys(theme.css_variables).length === 0) {
    root.removeAttribute("data-active-theme");
    document.getElementById(STYLE_ID)?.remove();
    return;
  }

  let style = document.getElementById(STYLE_ID) as HTMLStyleElement | null;
  if (!style) {
    style = document.createElement("style");
    style.id = STYLE_ID;
    document.head.append(style);
  }
  const rule = tokenRule(style);
  rule.style.cssText = "";
  for (const [name, value] of Object.entries(theme.css_variables)) {
    // Keep unmeasured typography out of editor panes until the rendered probe passes (D102).
    if (!typography && (name === "--text-size" || name === "--font-text")) continue;
    rule.style.setProperty(name, value);
  }
  root.setAttribute("data-active-theme", theme.theme_id);
}

/** Ignores a response from a vault-open callback that has since been superseded. */
export function applyThemeForGeneration(
  theme: ThemeLoad | null,
  requestGeneration: number,
  currentGeneration: number,
): boolean {
  if (requestGeneration !== currentGeneration) return false;
  applyTheme(theme);
  return true;
}

/** Loads the current vault theme, ignoring results from an earlier refresh or vault open. */
export function loadActiveTheme(reset = false): Promise<void> {
  const requestGeneration = ++themeLoadGeneration;
  if (reset) applyTheme(null);
  return host
    .themeActive()
    .then((theme) => {
      // The theme's tokens decide the chrome tint, so the material is shown after them.
      if (applyThemeForGeneration(theme, requestGeneration, themeLoadGeneration)) return refreshWindowMaterial();
    })
    .catch((error: unknown) => {
      if (applyThemeForGeneration(null, requestGeneration, themeLoadGeneration)) {
        console.error("Could not load the active theme:", error);
      }
    });
}
