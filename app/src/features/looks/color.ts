// Color sums for the picker and for reading text on a background.

export interface Rgb { r: number; g: number; b: number }
/** Hue 0 to 360, saturation and brightness 0 to 1. */
export interface Hsv { h: number; s: number; v: number }

/** Reads `#rgb`, `#rrggbb` and the computed `rgb()` form. Null for anything else. */
export function parseColor(text: string): Rgb | null {
  const code = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(text.trim())?.[1];
  if (code) {
    const full = code.length === 3 ? [...code].map((digit) => digit + digit).join("") : code;
    const [r, g, b] = [0, 2, 4].map((from) => Number.parseInt(full.slice(from, from + 2), 16));
    return { r, g, b };
  }
  const parts = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)\s*(?:[,/]\s*([\d.]+)(%?)\s*)?\)$/i.exec(text.trim());
  if (!parts || (parts[4] !== undefined && Number(parts[4]) < (parts[5] ? 100 : 1))) return null;
  const [r, g, b] = parts.slice(1, 4).map((part) => Math.round(Number(part)));
  return { r, g, b };
}

export const toHex = ({ r, g, b }: Rgb): string =>
  `#${[r, g, b].map((part) => Math.max(0, Math.min(255, Math.round(part))).toString(16).padStart(2, "0")).join("")}`;

export function toHsv({ r, g, b }: Rgb): Hsv {
  const [red, green, blue] = [r / 255, g / 255, b / 255];
  const v = Math.max(red, green, blue);
  const range = v - Math.min(red, green, blue);
  if (range === 0) return { h: 0, s: 0, v };
  const sixth = v === red
    ? ((green - blue) / range + 6) % 6
    : v === green ? (blue - red) / range + 2 : (red - green) / range + 4;
  return { h: sixth * 60, s: range / v, v };
}

export function fromHsv({ h, s, v }: Hsv): Rgb {
  const part = (shift: number) => {
    const k = (shift + h / 60) % 6;
    return 255 * (v - v * s * Math.max(0, Math.min(k, 4 - k, 1)));
  };
  return { r: part(5), g: part(3), b: part(1) };
}

function luminance({ r, g, b }: Rgb): number {
  const [red, green, blue] = [r, g, b].map((part) => {
    const share = part / 255;
    return share <= 0.04045 ? share / 12.92 : ((share + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
}

/** The WCAG contrast ratio, from 1 to 21. */
export function contrast(a: Rgb, b: Rgb): number {
  const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

/** Near black or near white, whichever reads better on `background`. */
export function textOn(background: Rgb): string {
  const [dark, light] = ["#1a1a1a", "#f5f5f5"];
  return contrast(parseColor(dark)!, background) >= contrast(parseColor(light)!, background) ? dark : light;
}
