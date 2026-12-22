// The vault's own stylesheet (REQ-WRK-19 to REQ-WRK-21). The core reads and filters the
// file; here its text goes into the last cascade layer as one constructed stylesheet.

import { errorText, host } from "../../host";
import type { FreeFormCssLoad } from "../../host";
import { setState } from "../../state/vault";

const nothing: FreeFormCssLoad = { enabled: false, safe_start: false, css: "", hash: "", keep_previous: false };

let applied: { hash: string; sheet: CSSStyleSheet } | null = null;
/** The version whose line heights moved, so a reload does not measure it again. */
let refused = "";
let request = 0;

const layered = (css: string) => `@layer user-override {\n${css}\n}`;

function show(next: { hash: string; sheet: CSSStyleSheet } | null): void {
  const others = document.adoptedStyleSheets.filter((sheet) => sheet !== applied?.sheet);
  document.adoptedStyleSheets = next ? [...others, next.sheet] : others;
  applied = next;
}

/** Resolves once the workbench and the palette are on screen and painted. */
async function workbenchPainted(current: () => boolean): Promise<void> {
  const up = () => document.querySelector(".workspace-shell") && document.querySelector('[data-part="palette"]');
  while (current() && !up()) await new Promise((resolve) => setTimeout(resolve, 50));
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
}

async function apply(loaded: FreeFormCssLoad, current: () => boolean): Promise<void> {
  if (!loaded.enabled || (!loaded.css && !loaded.keep_previous)) return show(null);
  if (loaded.keep_previous || loaded.hash === applied?.hash || loaded.hash === refused) return;
  // The check draws a real note. Taking it from the workspace keeps the editor in that one
  // chunk, which is loading anyway.
  const { lineHeightsMove } = await import("../workspace/Workspace");
  if (!current()) return;
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(layered(loaded.css));
  const previous = applied;
  show({ hash: loaded.hash, sheet });
  // Measured and taken back before the browser paints, so a refused version never shows.
  const kept = !lineHeightsMove(loaded.css, sheet);
  if (!kept) {
    show(previous);
    refused = loaded.hash;
    setState("notice", "Your CSS was not applied: lines of a note changed height when the cursor moved.");
  }
  void workbenchPainted(current).then(() => {
    if (current()) return host.freeFormCssReady(loaded.hash, kept).then(() => setState("problemsVersion", (version) => version + 1));
  }).catch((error: unknown) => console.error("Could not record that the workbench is up:", error));
}

/** Reads the stylesheet again. A later call supersedes an earlier one, and a read that
 *  fails keeps what is applied, unless `reset` says another vault opened. */
export async function loadFreeFormCss(reset = false): Promise<void> {
  const mine = ++request;
  const current = () => mine === request;
  if (reset) {
    show(null);
    refused = "";
  }
  try {
    const loaded = await host.freeFormCssLoad();
    if (current()) await apply(loaded, current);
    if (current()) setState("problemsVersion", (version) => version + 1);
    if (reset && loaded.safe_start) setState("notice", "Safe start: your free-form CSS is not applied.");
  } catch (error) {
    if (current()) console.error("Could not load the free-form stylesheet:", errorText(error));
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
