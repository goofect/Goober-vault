// What the theme editor offers to change, and how one change turns a theme into the next.
// The core decides what a value may be (crates/core/src/theme.rs); these are its token names.

import type { ThemeDocument } from "../../../host";

export interface ColorToken {
  token: string;
  tip: string;
  /** The CSS variable that shows what is drawn while the theme leaves this one out. */
  shows: string;
  /** May be see-through, so it has an opacity as well. */
  seeThrough?: true;
}
export const COLORS: readonly ColorToken[] = [
  { token: "--surface-canvas", tip: "Page", shows: "--surface-base" },
  { token: "--surface-sidebar", tip: "Sidebar and bars", shows: "--surface-elevated" },
  { token: "--surface-menu", tip: "Menus", shows: "--surface-overlay" },
  { token: "--surface-code", tip: "Code", shows: "--code-bg" },
  { token: "--surface-backdrop", tip: "Behind the spaces", shows: "--surface-window" },
  { token: "--ink-primary", tip: "Text", shows: "--text-primary" },
  { token: "--ink-muted", tip: "Quiet text", shows: "--text-secondary" },
  { token: "--color-accent", tip: "Accent and links", shows: "--accent" },
  { token: "--color-on-accent", tip: "Text on the accent", shows: "--accent-contrast" },
  { token: "--color-link-hover", tip: "Link under the pointer", shows: "--accent-strong" },
  { token: "--color-ornament", tip: "Marks", shows: "--ornament" },
  { token: "--border-subtle", tip: "Lines", shows: "--border-subtle", seeThrough: true },
  { token: "--border-control", tip: "Edges of controls", shows: "--border-control", seeThrough: true },
  { token: "--color-selection", tip: "Selection", shows: "--selection", seeThrough: true },
  { token: "--color-highlight", tip: "Highlight", shows: "--mark", seeThrough: true },
];

export interface SizeToken { token: string; tip: string; unit: "px" | "em"; min: number; max: number; step: number; shows: string }
export const SIZES: readonly SizeToken[] = [
  { token: "--radius", tip: "Corners", unit: "px", min: 0, max: 48, step: 1, shows: "--radius" },
  { token: "--radius-small", tip: "Corners of rows, tabs and fields", unit: "px", min: 0, max: 48, step: 1, shows: "--radius-small" },
  { token: "--row-height", tip: "Row height", unit: "px", min: 22, max: 44, step: 1, shows: "--row-height" },
  { token: "--bar-height", tip: "Height of the top bars", unit: "px", min: 32, max: 72, step: 1, shows: "--bar-height" },
  { token: "--control-radius", tip: "Corners of controls", unit: "px", min: 0, max: 40, step: 1, shows: "--control-radius" },
  { token: "--border-width", tip: "Line width", unit: "px", min: 0, max: 8, step: 1, shows: "--border-width" },
  { token: "--space-unit", tip: "Spacing", unit: "px", min: 3, max: 6, step: 0.5, shows: "--space" },
  { token: "--frame-gap", tip: "Window margin", unit: "px", min: 0, max: 48, step: 1, shows: "--frame-gap" },
  { token: "--pane-gap", tip: "Gap between spaces", unit: "px", min: 0, max: 32, step: 1, shows: "--pane-gap" },
  { token: "--shadow-size", tip: "Shadow", unit: "px", min: 0, max: 32, step: 1, shows: "" },
  { token: "--blur", tip: "Blur behind see-through parts", unit: "px", min: 0, max: 40, step: 1, shows: "--blur" },
  { token: "--press-offset", tip: "Movement when pressed", unit: "px", min: 0, max: 4, step: 1, shows: "--press-offset" },
  { token: "--text-size", tip: "Text size", unit: "px", min: 10, max: 14, step: 0.5, shows: "--text-size" },
  { token: "--display-size", tip: "Title size", unit: "em", min: 1, max: 4, step: 0.1, shows: "--display-size" },
  { token: "--label-tracking", tip: "Letter spacing of labels", unit: "em", min: 0, max: 0.2, step: 0.01, shows: "--label-spacing" },
];

export interface ChoiceToken { token: string; tip: string; choices: readonly string[] }
export const CHOICES: readonly ChoiceToken[] = [
  { token: "--lines", tip: "Lines around the window, bars, tables and boards", choices: ["none", "ruled"] },
  { token: "--chosen-mark", tip: "Mark of the chosen tab and note", choices: ["fill", "underline"] },
  { token: "--link-style", tip: "Links in a note", choices: ["accent", "text"] },
  { token: "--shadow-style", tip: "Kind of shadow", choices: ["soft", "hard"] },
  { token: "--pane-style", tip: "Spaces", choices: ["flat", "raised"] },
  { token: "--heading-weight", tip: "Heading weight", choices: ["400", "500", "600", "700"] },
  { token: "--heading-case", tip: "Heading letters", choices: ["none", "uppercase"] },
  { token: "--label-case", tip: "Label letters", choices: ["none", "uppercase"] },
  { token: "--ornament-shape", tip: "Shape of marks", choices: ["burst", "circle", "square", "none"] },
  { token: "--note-glow", tip: "Glow behind a note", choices: ["soft", "none"] },
  { token: "--window-material", tip: "See-through window (macOS and Windows)", choices: ["none", "auto", "vibrancy", "mica", "acrylic"] },
];

export const FONTS: readonly { token: string; tip: string; fallback: string }[] = [
  { token: "--font-ui", tip: "Typeface of the app", fallback: "system-ui, sans-serif" },
  { token: "--font-text", tip: "Typeface of notes", fallback: "system-ui, sans-serif" },
  { token: "--font-heading", tip: "Typeface of headings", fallback: "system-ui, sans-serif" },
  { token: "--font-code", tip: "Typeface of code", fallback: "ui-monospace, monospace" },
];

/** What the core takes as a live background (crates/core/src/theme/backdrop.rs). */
export const BACKDROP_KINDS = ["mp4", "webm", "gif", "webp", "png", "jpg", "jpeg"] as const;

/** Gradients and shadow lists, written by hand. The core refuses anything that names a file. */
export const PAINTS: readonly { token: string; tip: string; example: string }[] = [
  ...["window", "space", "tab", "sidebar", "bar", "menu", "control"].map((part) => ({
    token: `--paint-${part}`,
    tip: `Gradient on ${part === "window" ? "the window" : part === "bar" ? "bars" : part === "tab" ? "tabs" : `the ${part}`}`,
    example: "linear-gradient(135deg, #ffffff, #eef0ff)",
  })),
  ...["space", "menu", "control", "pressed"].map((part) => ({
    token: `--shadow-${part}`,
    tip: `Shadows of ${part === "pressed" ? "a pressed control" : `the ${part}`}`,
    example: "0 2px 8px rgb(0 0 0 / 0.2)",
  })),
  { token: "--heading-glow", tip: "Glow of headings", example: "0 0 12px #88aaff" },
];

/** The parts of the window a theme can set apart, and what it can say about each. */
export const PART_NAMES: readonly { part: "space" | "tab" | "bar" | "menu"; tip: string }[] = [
  { part: "space", tip: "Every space" },
  { part: "tab", tip: "Tabs" },
  { part: "bar", tip: "Status bar" },
  { part: "menu", tip: "Menus" },
];
export type PartSetting =
  | { token: string; tip: string; kind: "color" }
  | { token: string; tip: string; kind: "font" }
  | { token: string; tip: string; kind: "size"; min: number; max: number }
  | { token: string; tip: string; kind: "choice"; choices: readonly string[] };
export function partSettings(part: (typeof PART_NAMES)[number]["part"]): PartSetting[] {
  const of = (what: string) => `--${part}-${what}`;
  return [
    { token: of("ink"), tip: "Text color", kind: "color" },
    { token: of("font"), tip: "Typeface", kind: "font" },
    // Text in a space follows the theme's text size, so that lines keep their height.
    ...(part === "space" ? [] : [{ token: of("size"), tip: "Text size", kind: "size", min: 10, max: 24 } as const]),
    { token: of("weight"), tip: "Weight", kind: "choice", choices: ["100", "300", "400", "500", "600", "700", "900"] },
    { token: of("radius"), tip: "Corners", kind: "size", min: 0, max: 48 },
    { token: of("pad"), tip: "Space around", kind: "size", min: 0, max: 60 },
    { token: of("border"), tip: "Border", kind: "size", min: 0, max: 8 },
    { token: of("border-style"), tip: "Border line", kind: "choice", choices: ["solid", "dashed", "dotted", "double"] },
    { token: of("border-color"), tip: "Border color", kind: "color" },
  ];
}

const OF_AN_APPEARANCE = new Set([
  ...[...COLORS, ...PAINTS].map((each) => each.token),
  ...PART_NAMES.flatMap(({ part }) => partSettings(part)).filter((each) => each.kind === "color").map((each) => each.token),
]);

/** The value `token` has where `dark` is shown. */
export const valueOf = (document: ThemeDocument, token: string, dark: boolean): string | undefined =>
  (dark && document.dark && OF_AN_APPEARANCE.has(token) ? document.dark : document.tokens)[token];

/** The theme with one value set, or left out for null. Colors go to the appearance shown when
 *  dark has its own; everything else is one for both. */
export function withValue(document: ThemeDocument, token: string, value: string | null, dark: boolean): ThemeDocument {
  const inDark = dark && document.dark !== null && OF_AN_APPEARANCE.has(token);
  const values = { ...(inDark ? document.dark! : document.tokens) };
  if (value === null) delete values[token];
  else values[token] = value;
  return inDark ? { ...document, dark: values } : { ...document, tokens: values };
}

/** Gives dark its own colors, starting from the ones both have, or takes them away. */
export function withOwnDark(document: ThemeDocument, own: boolean): ThemeDocument {
  if (!own) return { ...document, dark: null };
  return { ...document, dark: Object.fromEntries(Object.entries(document.tokens).filter(([token]) => OF_AN_APPEARANCE.has(token))) };
}

/** `#rrggbbaa` taken apart. Six digits are solid. */
export function splitAlpha(value: string): { color: string; alpha: number } {
  const found = /^(#[0-9a-f]{6})([0-9a-f]{2})$/i.exec(value);
  return found ? { color: found[1], alpha: Math.round((Number.parseInt(found[2], 16) / 255) * 100) } : { color: value, alpha: 100 };
}
export const joinAlpha = (color: string, alpha: number): string =>
  alpha >= 100 ? color : `${color}${Math.round((Math.max(0, alpha) / 100) * 255).toString(16).padStart(2, "0")}`;

/** The first family of a list, without its quotes. */
export const firstFamily = (list: string): string => list.split(",")[0].trim().replace(/^["']|["']$/g, "");

/** `name`, or `name 2` and so on: one that no theme listed has. */
export function freeThemeName(name: string, taken: readonly string[]): string {
  if (!taken.includes(name)) return name;
  let number = 2;
  while (taken.includes(`${name} ${number}`)) number += 1;
  return `${name} ${number}`;
}
