import { createEffect, createSignal } from "solid-js";

const [appearanceVersion, setAppearanceVersion] = createSignal(0);

/** Subscribe within a component owner to remeasure CSS-sized virtual rows. */
export function onAppearanceChange(callback: () => void) {
  let seen = appearanceVersion();
  createEffect(() => {
    const current = appearanceVersion();
    if (current === seen) return;
    seen = current;
    callback();
  });
}

/** Notifies size-sensitive views after a root appearance attribute changes. */
export function notifyAppearanceChanged() {
  setAppearanceVersion((version) => version + 1);
}

// Light or dark and compact density are this device's, kept outside the vault (REQ-WRK-57).
const MODE = "notes.appearance";
const DENSITY = "notes.density";

const systemIsDark = () => globalThis.matchMedia?.("(prefers-color-scheme: dark)").matches === true;

/** Light or dark is what shows now: the person's choice, or else the system's. Reading it
 *  inside an effect runs that again when it changes. */
export function showsDark(): boolean {
  appearanceVersion();
  const chosen = document.documentElement.dataset.theme;
  return chosen ? chosen === "dark" : systemIsDark();
}

/** Whether compact density is on. Followed by an effect in the same way. */
export function showsCompact(): boolean {
  appearanceVersion();
  return document.documentElement.dataset.density === "compact";
}

function keep(key: string, value: string | null) {
  if (value === null) localStorage.removeItem(key);
  else localStorage.setItem(key, value);
}

export function restoreAppearance(): void {
  const root = document.documentElement;
  const mode = localStorage.getItem(MODE);
  if (mode === "light" || mode === "dark") root.dataset.theme = mode;
  if (localStorage.getItem(DENSITY) === "compact") root.dataset.density = "compact";
  globalThis.matchMedia?.("(prefers-color-scheme: dark)").addEventListener?.("change", notifyAppearanceChanged);
}

export function toggleLightDark(): void {
  const root = document.documentElement;
  const dark = root.dataset.theme === "dark" || (!root.dataset.theme && systemIsDark());
  const next = dark ? "light" : "dark";
  root.dataset.theme = next;
  // Choosing what the system shows goes back to following it at the next start.
  keep(MODE, (next === "dark") === systemIsDark() ? null : next);
  notifyAppearanceChanged();
}

export function toggleDensity(): void {
  const root = document.documentElement;
  if (root.dataset.density === "compact") delete root.dataset.density;
  else root.dataset.density = "compact";
  keep(DENSITY, root.dataset.density ?? null);
  notifyAppearanceChanged();
}
