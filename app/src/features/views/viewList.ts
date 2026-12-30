// The folder's saved views by name, for the commands that open them (REQ-WRK-38).

import { createSignal } from "solid-js";
import { errorText, host } from "../../host";
import type { SavedViewSpec } from "../../host";

const [viewList, setViewList] = createSignal<readonly SavedViewSpec[]>([]);
export { viewList };

export async function refreshViews(): Promise<void> {
  try {
    setViewList((await host.savedViewsList()).views);
  } catch (error) {
    console.error("Could not list the saved views:", errorText(error));
  }
}
