// The free-form stylesheet (D156). Rust reads and checks the file and the renderer only
// receives serialized text. It is adopted as one constructed stylesheet wrapped in the last
// layer, so the app's own layers, declared first, can never be reached from inside it.

import { createSignal } from "solid-js";
import { host } from "../../host";
import type { FreeFormCssLoad } from "../../host";

const FALLBACK_ID = "free-form-css";
let applied: CSSStyleSheet | null = null;
let loadGeneration = 0;
const [freeFormEnabled, setFreeFormEnabled] = createSignal(false);

/** Whether this device has the free-form stylesheet turned on. */
export { freeFormEnabled };

/** The text that goes into the stylesheet. A newline keeps a trailing comment off the brace. */
export function wrapFreeFormCss(css: string): string {
  return `@layer user-override {\n${css}\n}`;
}

function clearApplied(): void {
  if (applied) {
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter((sheet) => sheet !== applied);
    applied = null;
  }
  document.getElementById(FALLBACK_ID)?.remove();
}

/** Replaces what is applied. A failure leaves the previous stylesheet in place. */
function adopt(css: string): void {
  const text = wrapFreeFormCss(css);
  if ("adoptedStyleSheets" in document && typeof CSSStyleSheet === "function") {
    const next = new CSSStyleSheet();
    try {
      next.replaceSync(text);
    } catch (error) {
      console.error("Could not apply the free-form stylesheet:", error);
      return;
    }
    const previous = applied;
    document.getElementById(FALLBACK_ID)?.remove();
    document.adoptedStyleSheets = [...document.adoptedStyleSheets.filter((sheet) => sheet !== previous), next];
    applied = next;
    return;
  }
  // A webview without constructed stylesheets gets one style element instead.
  let style = document.getElementById(FALLBACK_ID) as HTMLStyleElement | null;
  if (!style) {
    style = document.createElement("style");
    style.id = FALLBACK_ID;
    document.head.append(style);
  }
  style.textContent = text;
}

/** Applies a load result: off applies nothing, a refused version keeps the previous one. */
export function applyFreeFormCss(loaded: FreeFormCssLoad | null): void {
  setFreeFormEnabled(loaded?.enabled ?? false);
  if (!loaded || !loaded.enabled) {
    clearApplied();
    return;
  }
  if (loaded.keep_previous) return;
  if (loaded.css === "") clearApplied();
  else adopt(loaded.css);
}

/**
 * Reads the stylesheet for the open vault. A later call or a vault switch supersedes an
 * earlier one, and a failed read keeps whatever is applied, unless `reset` is set for a new vault.
 */
export function loadFreeFormCss(reset = false): Promise<void> {
  const request = ++loadGeneration;
  if (reset) applyFreeFormCss(null);
  return host
    .freeFormCssLoad()
    .then((loaded) => {
      if (request === loadGeneration) applyFreeFormCss(loaded);
    })
    .catch((error: unknown) => {
      if (request === loadGeneration) console.error("Could not load the free-form stylesheet:", error);
    });
}

/** Turns the switch on or off for this device and applies the result. */
export async function setFreeFormCssEnabled(enabled: boolean): Promise<void> {
  const request = ++loadGeneration;
  const loaded = await host.freeFormCssSetEnabled(enabled);
  if (request === loadGeneration) applyFreeFormCss(loaded);
}
