// Native window materials (W2b, D154) as the renderer sees them.
//
// The shell resolves the theme's `--window-material` token and applies the material to the
// whole window. Here the renderer only learns which material the window shows now, and lets
// chrome surfaces (docks, dock strips, the status bar) show it through a tint of the theme's
// own surface colour. Editor and reading surfaces stay opaque.
//
// Contrast fallback: the tint is the smallest opacity at which both text tokens still reach
// WCAG AA (4.5:1) over the lightest and darkest backdrop the material can show. When no tint
// below 100% does, the chrome stays opaque, which looks the same as `none`.

import { host } from "../../host";
import type { AppliedWindowMaterial } from "../../host";

export type Rgb = readonly [number, number, number];

export const MATERIAL_CONTRAST_MINIMUM = 4.5;
export const MATERIAL_TINT_STEPS = [0.4, 0.5, 0.6, 0.7, 0.8, 0.9] as const;

/** sRGB channel bounds (0 to 1) of what a material can show behind the window.
 *  Mica and vibrancy follow the OS appearance and blur the desktop into a light or dark
 *  backdrop; acrylic shows whatever is behind the window, so it can be any colour. */
export function materialBackdropRange(material: AppliedWindowMaterial, osDark: boolean): readonly [number, number] {
  if (material === "acrylic") return [0, 1];
  return osDark ? [0, 0.35] : [0.65, 1];
}

function linear(channel: number): number {
  return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
}

export function relativeLuminance([r, g, b]: Rgb): number {
  return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
}

export function contrastRatio(left: Rgb, right: Rgb): number {
  const a = relativeLuminance(left);
  const b = relativeLuminance(right);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

/** `top` at `alpha` over a grey backdrop, composited in sRGB as browsers do. */
function over(top: Rgb, alpha: number, backdrop: number): Rgb {
  return [
    top[0] * alpha + backdrop * (1 - alpha),
    top[1] * alpha + backdrop * (1 - alpha),
    top[2] * alpha + backdrop * (1 - alpha),
  ];
}

/** The smallest tint that keeps every text colour readable over the whole backdrop range,
 *  or 1 (opaque) when none does. Luminance rises with each channel, so the darkest and
 *  lightest backdrops bound every backdrop between them; both ends must pass on the same
 *  side of the text colour, or some backdrop in between matches the text. */
export function chromeTint(surface: Rgb, texts: readonly Rgb[], range: readonly [number, number]): number {
  for (const alpha of MATERIAL_TINT_STEPS) {
    const dark = over(surface, alpha, range[0]);
    const light = over(surface, alpha, range[1]);
    const readable = texts.every((text) => {
      const textLuminance = relativeLuminance(text);
      const sameSide = (relativeLuminance(dark) > textLuminance) === (relativeLuminance(light) > textLuminance);
      return sameSide
        && contrastRatio(dark, text) >= MATERIAL_CONTRAST_MINIMUM
        && contrastRatio(light, text) >= MATERIAL_CONTRAST_MINIMUM;
    });
    if (readable) return alpha;
  }
  return 1;
}

/** Parses the `rgb()`/`rgba()` form that getComputedStyle gives. Anything else (or a colour
 *  that is not opaque) is null, and the caller keeps the chrome opaque. */
export function parseComputedRgb(value: string): Rgb | null {
  const match = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)(?:\s*[,/]\s*([\d.]+%?))?\s*\)$/.exec(value.trim());
  if (!match) return null;
  if (match[4] !== undefined) {
    const alpha = match[4].endsWith("%") ? Number.parseFloat(match[4]) / 100 : Number.parseFloat(match[4]);
    if (alpha < 1) return null;
  }
  const channels = [match[1], match[2], match[3]].map((channel) => Number.parseFloat(channel!) / 255);
  return channels.every((channel) => Number.isFinite(channel) && channel >= 0 && channel <= 1)
    ? channels as unknown as Rgb
    : null;
}

function tokenColour(root: HTMLElement, token: string): Rgb | null {
  const probe = document.createElement("span");
  probe.style.cssText = `position:absolute;width:0;height:0;overflow:hidden;color:var(${token})`;
  root.append(probe);
  try {
    return parseComputedRgb(getComputedStyle(probe).color);
  } finally {
    probe.remove();
  }
}

function osPrefersDark(): boolean {
  return typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches;
}

let shown: AppliedWindowMaterial = "none";
let chromeRules: Promise<unknown> | null = null;

/** Marks the root with the material the window shows, and sets the chrome tint. */
export function showWindowMaterial(material: AppliedWindowMaterial): void {
  shown = material;
  const root = document.documentElement;
  if (material === "none") {
    root.removeAttribute("data-window-material");
    root.style.removeProperty("--window-material-tint");
    return;
  }
  const surface = tokenColour(document.body ?? root, "--surface-elevated");
  const texts = [tokenColour(document.body ?? root, "--text-primary"), tokenColour(document.body ?? root, "--text-secondary")];
  const tint = surface && texts.every(Boolean)
    ? chromeTint(surface, texts as Rgb[], materialBackdropRange(material, osPrefersDark()))
    : 1;
  // Most windows never show a material, so its rules load on first use, not at startup.
  chromeRules ??= import("../../styles/materials.css").catch(() => { chromeRules = null; });
  root.setAttribute("data-window-material", material);
  root.style.setProperty("--window-material-tint", `${Math.round(tint * 100)}%`);
}

let refreshSequence = 0;

/** Asks the shell to resolve the material again and shows the answer. A later call wins. */
export function refreshWindowMaterial(): Promise<void> {
  const sequence = ++refreshSequence;
  return Promise.resolve().then(() => host.windowMaterialRefresh()).then((material) => {
    if (sequence === refreshSequence) showWindowMaterial(material);
  }).catch((error: unknown) => {
    if (sequence !== refreshSequence) return;
    showWindowMaterial("none");
    console.error("Could not read the window material:", error);
  });
}

let watching = false;

/** OS reduced transparency and appearance can change while the app runs. A person changes
 *  them in another app, so the window regaining focus is when to look again. */
export function watchWindowMaterial(): void {
  if (watching || typeof window === "undefined") return;
  watching = true;
  window.addEventListener("focus", () => void refreshWindowMaterial());
  if (typeof matchMedia === "function") {
    matchMedia("(prefers-color-scheme: dark)").addEventListener?.("change", () => showWindowMaterial(shown));
  }
}
