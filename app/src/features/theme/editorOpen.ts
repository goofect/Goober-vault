// Whether the theme editor is open (REQ-WRK-55). Small enough for startup: the editor loads on demand.

import { createSignal } from "solid-js";
import { closeLookPanel } from "../looks/looks";

const [themeEditorOpen, setThemeEditorOpen] = createSignal(false);
export { themeEditorOpen };

export function openThemeEditor(): void {
  closeLookPanel();
  setThemeEditorOpen(true);
}
export const closeThemeEditor = () => setThemeEditorOpen(false);
