import { createSignal } from "solid-js";
import { notifyAppearanceChanged } from "../../state/appearance";
import { host } from "../../host";
import type { ThemeDiagnostic, ThemeLoad } from "../../host";

const STYLE_ID = "active-theme-tokens";
/** What a theme may say about one part of the window (crates/core/src/theme/parts.rs). */
const PART_SETTING = /^--(?:space|tab|bar|menu)-(?:ink|font|size|weight|radius|pad|border|border-style|border-color)$/;
const [themeParts, setThemeParts] = createSignal<ReadonlySet<string>>(new Set());
/** The settings of parts that the drawn theme has, such as `tab-ink`. */
export { themeParts };

/** What the theme sets on the status bar or the menus, so that what is in them can follow
 *  (workspace.css). */
export function dressOf(part: "bar" | "menu") {
  const sets = (what: string) => (themeParts().has(`${part}-${what}`) ? "" : undefined);
  return { "data-own-colors": sets("ink"), "data-own-size": sets("size") };
}
let themeLoadGeneration = 0;
const [activeThemeWarnings, setActiveThemeWarnings] = createSignal<ThemeDiagnostic[]>([]);

export function currentThemeWarnings(): ThemeDiagnostic[] {
  return activeThemeWarnings();
}

/** Theme values that need rules of their own (themeMaterials.css), and the flag for each. */
const MATERIALS: Readonly<Record<string, string>> = {
  "--surface-window": "window",
  "--pane-gap": "gap",
  "--space-paint": "space",
  "--pane-shadow": "space-shadow",
  "--sidebar-paint": "sidebar",
  "--bar-paint": "bar",
  "--menu-paint": "menu",
  "--blur": "blur",
  "--control-radius": "control-radius",
  "--control-paint": "control-paint",
  "--control-shadow": "control-shadow",
  "--pressed-shadow": "pressed",
  "--press-offset": "press",
  "--heading-glow": "glow",
  "--tab-paint": "tab",
};

/** Theme words that choose between two ways of drawing; each one is flagged as `name-word`. */
const WORDS = ["--lines", "--chosen-mark", "--link-style"];

type Values = Record<string, string> | undefined;
const setsOf = (theme: ThemeLoad | null) =>
  [theme?.css_variables, theme?.light_css_variables, theme?.dark_css_variables] as Values[];

/** The flags of what a theme paints. */
function flagsOf(sets: Values[]): Set<string> {
  const names = sets.flatMap((set) => Object.keys(set ?? {}));
  const words = sets.flatMap((set) => WORDS.flatMap((name) => (set?.[name] ? `${name.slice(2)}-${set[name]}` : [])));
  return new Set([...names.flatMap((name) => MATERIALS[name] ?? []), ...words]);
}

/** Flags the root with what the theme paints, and loads the rules only then. */
function showMaterials(sets: Values[]): void {
  const names = sets.flatMap((set) => Object.keys(set ?? {}));
  const flags = flagsOf(sets);
  const parts = new Set(names.filter((name) => PART_SETTING.test(name)).map((name) => name.slice(2)));
  setThemeParts(parts);
  const root = document.documentElement;
  for (const [key, values] of [["materials", flags], ["themeParts", parts]] as const) {
    if (values.size === 0) delete root.dataset[key];
    else root.dataset[key] = [...values].join(" ");
  }
  if (flags.size || parts.size) void import("../../styles/themeMaterials.css");
}

/** The tokens layer of one of this file's stylesheets, emptied. */
function tokenLayer(id: string): CSSGroupingRule {
  let style = document.getElementById(id) as HTMLStyleElement | null;
  if (!style) {
    style = document.createElement("style");
    style.id = id;
    document.head.append(style);
  }
  const sheet = style.sheet;
  if (!sheet) throw new Error("The active theme stylesheet is unavailable.");
  if (sheet.cssRules.length === 0) sheet.insertRule("@layer tokens {}", 0);
  const layer = sheet.cssRules[0] as CSSGroupingRule;
  while (layer.cssRules.length > 0) layer.deleteRule(0);
  return layer;
}

/** Appends one rule to the layer and sets its values through the CSS object model. */
function addRule(layer: CSSGroupingRule, text: string, variables: { [name: string]: string }): void {
  const added = layer.cssRules[layer.insertRule(text, layer.cssRules.length)]!;
  const rule = ("style" in added ? added : (added as CSSGroupingRule).cssRules[0]) as CSSStyleRule;
  for (const [name, value] of Object.entries(variables)) rule.style.setProperty(name, value);
}

/** A theme's values on the root, or on what `inside` selects under it. One appearance's colors
 *  have rules of their own: for the one the person chose, or else the system's. */
function addTheme(layer: CSSGroupingRule, theme: ThemeLoad, root: string, inside = ""): void {
  // Typography tokens apply too: editor line boxes are fixed lengths (D23, D102).
  addRule(layer, `${root}${inside} {}`, theme.css_variables);
  for (const appearance of ["light", "dark"] as const) {
    const variables = theme[`${appearance}_css_variables`];
    if (!variables) continue;
    addRule(layer, `${root}[data-theme="${appearance}"]${inside} {}`, variables);
    addRule(layer, `@media (prefers-color-scheme: ${appearance}) { ${root}:not([data-theme])${inside} {} }`, variables);
  }
}

/** The themes single notes have (REQ-WRK-30), and the flags of what each paints. */
const [noteThemes, setNoteThemes] = createSignal<ReadonlyMap<string, string>>(new Map());
export { noteThemes };
let noteThemesDrawn = "[]";

/** Draws the themes that notes have, each inside `[data-note-theme]` alone. */
export function showNoteThemes(themes: readonly ThemeLoad[]): void {
  const next = JSON.stringify(themes);
  if (next === noteThemesDrawn) return;
  noteThemesDrawn = next;
  const layer = tokenLayer("note-theme-tokens");
  const flags = new Map(themes.map((theme) => {
    addTheme(layer, theme, ":root", ` [data-note-theme="${theme.theme_id}"]`);
    return [theme.theme_id!, [...flagsOf(setsOf(theme))].join(" ")] as const;
  }));
  if ([...flags.values()].some(Boolean)) void import("../../styles/themeMaterials.css");
  setNoteThemes(flags);
  notifyAppearanceChanged();
}

/** The background the drawn theme names, and how much of it shows through the spaces. */
export interface Backdrop { name: string; show: number }
const [backdrop, setBackdrop] = createSignal<Backdrop | null>(null, {
  equals: (a, b) => a?.name === b?.name && a?.show === b?.show,
});
export { backdrop };
/** What shows through while a theme names a background and does not say how much. */
export const BACKDROP_SHOW = 20;

function showBackdrop(variables: Record<string, string> | undefined): void {
  const name = variables?.["--backdrop-media"];
  if (!name) return void setBackdrop(null);
  const show = Number.parseFloat(variables["--backdrop-show"] ?? "");
  setBackdrop({ name, show: Number.isFinite(show) ? show : BACKDROP_SHOW });
}

/** Installs Rust-validated tokens in the tokens layer, then selects them with one root attribute. */
export function applyTheme(theme: ThemeLoad | null): void {
  setActiveThemeWarnings(
    theme?.diagnostics.filter((issue) => issue.severity === "warning") ?? [],
  );
  const root = document.documentElement;
  const sets = setsOf(theme);
  if (!theme?.theme_id || sets.every((set) => Object.keys(set ?? {}).length === 0)) {
    root.removeAttribute("data-active-theme");
    document.getElementById(STYLE_ID)?.remove();
    showMaterials([]);
    showBackdrop(undefined);
    notifyAppearanceChanged();
    return;
  }

  addTheme(tokenLayer(STYLE_ID), theme, ":root[data-active-theme]");
  root.setAttribute("data-active-theme", theme.theme_id);
  showMaterials(sets);
  showBackdrop(theme.css_variables);
  // A row's height may have changed, so the long lists measure again.
  notifyAppearanceChanged();
}

/** The theme last read from the vault; a new object each time, so the editor reads it again. */
const [drawnTheme, setDrawnTheme] = createSignal<{ id: string | null }>({ id: null });
export { drawnTheme };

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

let layoutTheme: string | null = null;

/** The theme the layout in use names, which stands before the person's own choice. */
export function drawWithTheme(theme: string | null): Promise<void> {
  layoutTheme = theme;
  // The theme's own stylesheet is read after its values, so both come from the same theme.
  return loadActiveTheme()
    .then(() => import("./freeFormCss"))
    .then(async (css) => void (await css.loadFreeFormCss()));
}

/** Loads the current vault theme, ignoring results from an earlier refresh or vault open. */
export function loadActiveTheme(reset = false): Promise<void> {
  const requestGeneration = ++themeLoadGeneration;
  if (reset) applyTheme(null);
  return host
    .themeActive(layoutTheme)
    .then((theme) => {
      // The theme's tokens decide the chrome tint, so the material is shown after them.
      if (applyThemeForGeneration(theme, requestGeneration, themeLoadGeneration)) {
        setDrawnTheme({ id: theme.theme_id });
        return import("./material").then((m) => m.refreshWindowMaterial());
      }
    })
    .catch((error: unknown) => {
      if (applyThemeForGeneration(null, requestGeneration, themeLoadGeneration)) {
        console.error("Could not load the active theme:", error);
      }
    });
}
