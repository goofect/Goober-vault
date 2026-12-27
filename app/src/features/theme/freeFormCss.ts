// The vault's own stylesheet (REQ-WRK-19 to REQ-WRK-21). The core reads and filters the
// file; here its text goes into the last cascade layer as one constructed stylesheet.

import { createSignal } from "solid-js";
import { errorText, host } from "../../host";
import type { FreeFormCssLoad } from "../../host";
import { notifyAppearanceChanged } from "../../state/appearance";
import { installGuard } from "./guard";
import { setState } from "../../state/vault";

const nothing: FreeFormCssLoad = { enabled: false, safe_start: false, css: "", theme_css: "", hash: "", keep_previous: false };

let applied: { hash: string; sheet: CSSStyleSheet } | null = null;
/** The version whose line heights moved, so a reload does not measure it again. */
let refused = "";
let request = 0;
const [cssOn, setCssOn] = createSignal(false);
/** This device applies the vault's own stylesheet. */
export const freeFormCssOn = cssOn;

// Its own way back, which the stylesheet cannot reach (REQ-WRK-63).
installGuard(() => applied !== null, () => void setFreeFormCssEnabled(false).then(
  // Replaces the notice that said it was on.
  () => setState("notice", "Free-form CSS is off for this device."),
  (error: unknown) => setState("error", `Free-form CSS could not be turned off: ${errorText(error)}`)));

/** The theme's own file goes under the vault's, whatever their selectors. */
const layered = ({ theme_css, css }: FreeFormCssLoad) => `@layer theme-css {\n${theme_css}\n}\n@layer user-override {\n${css}\n}`;

function show(next: { hash: string; sheet: CSSStyleSheet } | null): void {
  const others = document.adoptedStyleSheets.filter((sheet) => sheet !== applied?.sheet);
  document.adoptedStyleSheets = next ? [...others, next.sheet] : others;
  // The focus guard draws only while the vault's CSS is on the page.
  document.documentElement.toggleAttribute("data-free-css", next !== null);
  if (applied !== next) notifyAppearanceChanged();
  applied = next;
}

/** Resolves once the workbench and the palette are on screen and painted. */
async function workbenchPainted(current: () => boolean): Promise<void> {
  const up = () => document.querySelector("[data-part=shell]") && document.querySelector('[data-part="palette"]');
  while (current() && !up()) await new Promise((resolve) => setTimeout(resolve, 50));
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
}

/** False when the file is on but this version of it was not kept. */
async function apply(loaded: FreeFormCssLoad, current: () => boolean): Promise<boolean> {
  setCssOn(loaded.enabled);
  if (!loaded.enabled || (!loaded.css && !loaded.theme_css && !loaded.keep_previous)) {
    show(null);
    return true;
  }
  if (loaded.hash === applied?.hash) return true;
  if (loaded.keep_previous || loaded.hash === refused) return false;
  // The check draws a real note. Taking it from the workspace keeps the editor in that one
  // chunk, which is loading anyway.
  const { lineHeightsMove } = await import("../workspace/Workspace");
  if (!current()) return true;
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(layered(loaded));
  const previous = applied;
  show({ hash: loaded.hash, sheet });
  // Measured and taken back before the browser paints, so a refused version never shows.
  const kept = !lineHeightsMove(loaded.theme_css + loaded.css, sheet);
  if (!kept) {
    show(previous);
    refused = loaded.hash;
    setState("notice", "Your CSS was not applied: lines of a note changed height when the cursor moved.");
  }
  void workbenchPainted(current).then(() => {
    if (current()) return host.freeFormCssReady(loaded.hash, kept).then(() => setState("problemsVersion", (version) => version + 1));
  }).catch((error: unknown) => console.error("Could not record that the workbench is up:", error));
  return kept;
}

/** Reads the stylesheet again. A later call supersedes an earlier one, and a read that
 *  fails keeps what is applied, unless `reset` says another vault opened. Resolves to
 *  false when this version of the file was not kept. */
export async function loadFreeFormCss(reset = false): Promise<boolean> {
  const mine = ++request;
  const current = () => mine === request;
  if (reset) {
    show(null);
    refused = "";
  }
  try {
    const loaded = await host.freeFormCssLoad();
    const kept = !current() || await apply(loaded, current);
    if (current()) setState("problemsVersion", (version) => version + 1);
    if (reset && loaded.safe_start) setState("notice", "Safe start: your free-form CSS is not applied.");
    return kept;
  } catch (error) {
    if (current()) console.error("Could not load the free-form stylesheet:", errorText(error));
    return true;
  }
}

/** Turns the stylesheet on or off for this device and applies the result. */
export async function setFreeFormCssEnabled(enabled: boolean): Promise<FreeFormCssLoad> {
  const mine = ++request;
  const current = () => mine === request;
  // Off takes effect here first, so it works even when the write fails.
  if (!enabled) await apply(nothing, current);
  refused = "";
  const loaded = await host.freeFormCssSetEnabled(enabled);
  if (current()) await apply(loaded, current);
  if (current()) setState("problemsVersion", (version) => version + 1);
  return loaded;
}
