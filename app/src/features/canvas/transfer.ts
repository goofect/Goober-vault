// Obsidian `.canvas` import (REQ-COL-04). The chosen file is only read; the core parses it and
// saves a new canvas view, never replacing one, which is then shown.

import { errorText, host } from "../../host";
import { canvasApi } from "../../host/api/canvas";
import { setState, state } from "../../state/vault";
import { setShownCanvas } from "./shownCanvas";

async function importAndShow(source: string): Promise<void> {
  try {
    const document = await canvasApi.canvasImport(source);
    setState({ error: null, notice: null });
    setShownCanvas({ viewId: document.view.id, name: document.view.name });
  } catch (error: unknown) {
    setState("error", `The canvas could not be imported: ${errorText(error)}`);
  }
}

export async function importObsidianCanvas(): Promise<void> {
  if (!state.info) return;
  const picked = await host.pickFile("Obsidian canvas", ["canvas"]);
  if (picked) await importAndShow(picked);
}

/** A `.canvas` file in the folder was opened. */
export async function offerCanvas(path: string): Promise<void> {
  const root = state.info?.root;
  if (!root) return;
  if (await host.askYesNo(`Import ${path} as a new canvas view and show it? The file is left as it is.`, "Open canvas")) {
    await importAndShow(`${root}/${path}`);
  }
}
