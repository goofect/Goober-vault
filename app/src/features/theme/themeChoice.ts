// Choosing a theme in the app (REQ-WRK-52). The choice is this device's and is kept
// outside the vault; the core lists what there is to choose from.

import { createSignal } from "solid-js";
import { errorText, host } from "../../host";
import type { ThemeList } from "../../host";
import { setState } from "../../state/vault";
import { activeLayout } from "../workspace/layoutSetting";
import { loadActiveTheme } from "./apply";

const [themeList, setThemeList] = createSignal<ThemeList>({ themes: [], chosen: null });
export { themeList };

export async function refreshThemes(): Promise<void> {
  try {
    setThemeList(await host.themeList());
  } catch (error) {
    console.error("Could not list the themes:", errorText(error));
  }
}

/** Keeps the choice and draws with it. None gives the vault's own theme back. */
export async function chooseTheme(id: string | null): Promise<void> {
  try {
    await host.themeChoose(id);
  } catch (error) {
    setState("error", errorText(error));
    return;
  }
  await Promise.all([
    refreshThemes(),
    loadActiveTheme(),
    import("./freeFormCss").then((css) => css.loadFreeFormCss()),
  ]);
  if (activeLayout()?.spec.theme) setState("notice", "This layout has its own theme. Your choice shows in layouts without one.");
}
